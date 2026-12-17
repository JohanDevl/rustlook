// The script Rustlook injects into the Outlook Web page. Version 4.
//
// It adds `__rustlook.call(request)`, which runs a `fetch` from inside the page and returns
// `{status, headers, json}`. For a request marked `binary: true` (a picture), a successful
// answer comes back as `json: {type, base64}`, up to MAX_BINARY bytes.
//
// Outlook Web authenticates its calls with headers it builds itself. For a request marked
// `session: true`, the script puts the same headers on Rustlook's call. To know them, it
// watches the calls the page makes to its own `/owa/service.svc` and remembers a short list
// of their headers. Those values stay in this closure, inside the page: nothing here returns
// them, logs them or stores them, and `__rustlook.session()` only says whether they are there.
//
// What the script must never do: return a cookie, an `Authorization` value or any other
// credential. Only the response headers listed in USEFUL_HEADERS are passed on, and string
// fields of an answer whose name says they are a credential (some answers of Outlook Web
// carry download tokens) are blanked before the answer leaves the page.
(() => {
  const VERSION = 4;
  if (window.__rustlook && window.__rustlook.version === VERSION) return;

  const USEFUL_HEADERS = ['content-type', 'retry-after', 'x-owa-error', 'x-calculatedbetarget'];
  // The headers of the page's own calls that say who is calling, as opposed to what is called.
  const SESSION_HEADERS = [
    'authorization',
    'x-anchormailbox',
    'x-owa-sessionid',
    'x-owa-hosted-ux',
    'x-req-source',
    'x-tenantid',
    'x-client-version',
    'prefer',
  ];
  const SESSION_PATH = '/owa/service.svc';
  const SECRET_FIELD = /token|canary|secret|password|credential/i;
  const REDACTED = '[REDACTED]';

  // Blanks credential-like string fields, in place.
  const scrub = (value, depth) => {
    if (value === null || typeof value !== 'object' || depth > 64) return;
    if (Array.isArray(value)) {
      for (const item of value) scrub(item, depth + 1);
      return;
    }
    for (const key of Object.keys(value)) {
      if (typeof value[key] === 'string' && SECRET_FIELD.test(key)) value[key] = REDACTED;
      else scrub(value[key], depth + 1);
    }
  };
  const MAX_TEXT = 4000;
  const MAX_BINARY = 2 * 1024 * 1024;

  // Bytes as base64, in slices: one call to fromCharCode per slice keeps the stack small.
  const toBase64 = (buffer) => {
    const bytes = new Uint8Array(buffer);
    let text = '';
    for (let start = 0; start < bytes.length; start += 0x8000) {
      text += String.fromCharCode.apply(null, bytes.subarray(start, start + 0x8000));
    }
    return btoa(text);
  };

  // Installed before the page's own scripts when the document was still loading.
  const early = document.readyState === 'loading';
  const nativeFetch = window.fetch;
  let session = null;

  const remember = (input, init) => {
    const url = new URL(typeof input === 'string' ? input : input.url, location.href);
    if (url.origin !== location.origin || url.pathname !== SESSION_PATH) return;
    const sent = new Headers((init && init.headers) || (input instanceof Request ? input.headers : undefined));
    if (!sent.has('authorization')) return;
    const headers = {};
    for (const name of SESSION_HEADERS) {
      const value = sent.get(name);
      if (value !== null) headers[name] = value;
    }
    session = {headers, at: Date.now()};
  };

  window.fetch = function (input, init) {
    try { remember(input, init); } catch (error) {}
    return nativeFetch.apply(this, arguments);
  };

  const call = async ({method, url, headers, body, timeoutMs, session: withSession, binary}) => {
    const target = new URL(url, location.origin);
    let sent = headers || {};
    if (withSession) {
      // The page's credentials only ever go back to the page's own origin.
      if (target.origin !== location.origin) return {status: 0, headers: {}, json: null, error: 'foreign-origin'};
      if (!session) return {status: 0, headers: {}, json: null, error: 'no-session'};
      sent = {...session.headers, ...sent};
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs || 30000);
    try {
      const response = await nativeFetch.call(window, target.toString(), {
        method: method || 'GET',
        headers: sent,
        body: body === undefined || body === null ? undefined : (typeof body === 'string' ? body : JSON.stringify(body)),
        credentials: 'include',
        signal: controller.signal,
      });
      const picked = {};
      for (const name of USEFUL_HEADERS) {
        const value = response.headers.get(name);
        if (value !== null) picked[name] = value;
      }
      if (binary && response.ok) {
        const buffer = await response.arrayBuffer();
        if (buffer.byteLength > MAX_BINARY) return {status: 0, headers: {}, json: null, error: 'too-large'};
        const type = response.headers.get('content-type') || '';
        return {status: response.status, headers: picked, json: {type, base64: toBase64(buffer)}};
      }
      const text = await response.text();
      let json = null;
      let parsed = false;
      try {
        if (text) { json = JSON.parse(text); parsed = true; scrub(json, 0); }
      } catch (error) {}
      const answer = {status: response.status, headers: picked, json};
      if (!parsed && text) answer.text = text.slice(0, MAX_TEXT);
      return answer;
    } catch (error) {
      const timedOut = error && error.name === 'AbortError';
      return {status: 0, headers: {}, json: null, error: timedOut ? 'timeout' : String(error)};
    } finally {
      clearTimeout(timer);
    }
  };

  // Whether the page has made an authenticated call yet, and how long ago. Never the values.
  const sessionState = () => ({
    ready: session !== null,
    ageMs: session ? Date.now() - session.at : null,
    early,
  });

  Object.defineProperty(window, '__rustlook', {
    value: Object.freeze({version: VERSION, call, session: sessionState}),
    configurable: true,
    enumerable: false,
    writable: false,
  });
})();
