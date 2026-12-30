# Fixtures

Anonymized answers of Outlook on the web, used by the tests of `rustlook-bridge` and
`rustlook-core`.

Rules for every file in this folder:

- No real data: names, addresses, subjects, bodies, ids and tenant details are replaced.
- No credentials of any kind: no tokens, cookies or `Authorization` values.
- Addresses use reserved domains such as `example.com`.

## `owa/`

Answers of Outlook Web, rebuilt by hand from their shape (key names and value types): no
value comes from a real mailbox.

| Fixture | Call |
|---|---|
| `me.json` | `GET /api/beta/me` |
| `get-account-information.json` | `POST /owa/service.svc?action=GetAccountInformation` |
| `find-folder.json` | `POST /owa/service.svc?action=FindFolder` |
| `find-item.json`, `find-item-error.json` | `POST /owa/service.svc?action=FindItem`, answered and refused |
| `get-item.json` | `POST /owa/service.svc?action=GetItem` |
| `get-meeting-request.json` | The same for an invitation |
| `get-calendar-event.json` | `POST /owa/service.svc?action=GetCalendarEvent`, for the meeting of that invitation |
| `get-calendar-view.json` | `POST /owa/service.svc?action=GetCalendarView`. Written by hand from what Outlook's own page reads, not taken from a real answer. The calendar itself was tried on a real mailbox |
| `get-persona.json` | `POST /owa/service.svc?action=GetPersona` |
| `create-item.json` | `POST /owa/service.svc?action=CreateItem` |
| `search.json` | `POST /searchservice/api/v2/query` |
| `settings-mail.json` | `GetMailboxMessageConfiguration` |
| `settings-display.json` | `GetUserConfiguration`, for `OWA.UserOptions` |
| `settings-junk.json` | `GetMailboxJunkEmailConfiguration` |
| `settings-replies.json` | `GetMailboxAutoReplyConfiguration` |

## `html/`

Sample mail bodies for the rendering regression tests of `rustlook-core`
(`crates/rustlook-core/tests/html_rendering.rs`). All of them are written by hand.

| Sample | What it covers |
|---|---|
| `plain-text.txt` | Plain text: paragraphs, `>` quotes, URLs |
| `simple.html` | Paragraphs, inline styles, nested lists, links, signature |
| `newsletter.html` | Layout tables, hidden preheader, tracking pixels, remote pictures, buttons |
| `nested-reply.html` | A reply written in Outlook to a reply written in Gmail |
| `inline-attachments.html` | `cid:` pictures, a `data:` picture, a remote picture |
| `signature.html` | A signature in nested tables, its pictures in text of no size |
| `office-table.html` | Word markup, a bordered data table, preformatted text |
| `hostile.html` | Scripts, event handlers, frames, forms, dangerous URLs and CSS |

Each sample has a `.tree` file next to it: the element tree it must produce. After a
deliberate change of the conversion, regenerate them with
`RUSTLOOK_BLESS=1 cargo test -p rustlook-core --test html_rendering` and review the diff.
