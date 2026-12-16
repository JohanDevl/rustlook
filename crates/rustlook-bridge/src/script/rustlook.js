// The script Rustlook injects into the Outlook Web page. Version 1.
//
// It adds one function, `__rustlook.call(request)`, which runs a `fetch` from inside the page
// (so with the page's own session) and returns `{status, headers, json}`.
//
// What it must never do: return a cookie, an `Authorization` value or any other credential.
// Only the response headers listed in USEFUL_HEADERS are passed on.
(() => {
  const VERSION = 1;
  if (window.__rustlook && window.__rustlook.version === VERSION) return;

  const USEFUL_HEADERS = ['content-type', 'retry-after', 'x-owa-error', 'x-calculatedbetarget'];
  const MAX_TEXT = 4000;

  const call = async ({method, url, headers, body, timeoutMs}) => {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs || 30000);
    try {
      const response = await fetch(new URL(url, location.origin).toString(), {
        method: method || 'GET',
        headers: headers || {},
        body: body === undefined || body === null ? undefined : (typeof body === 'string' ? body : JSON.stringify(body)),
        credentials: 'include',
        signal: controller.signal,
      });
      const text = await response.text();
      let json = null;
      let parsed = false;
      try {
        if (text) { json = JSON.parse(text); parsed = true; }
      } catch (error) {}
      const picked = {};
      for (const name of USEFUL_HEADERS) {
        const value = response.headers.get(name);
        if (value !== null) picked[name] = value;
      }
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

  Object.defineProperty(window, '__rustlook', {
    value: Object.freeze({version: VERSION, call}),
    configurable: true,
    enumerable: false,
    writable: false,
  });
})();
