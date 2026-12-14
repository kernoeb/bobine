# Bobine API and data format

The backend (`src/`) and the frontend (`ui/`) both follow this file. If one side needs a change, change this file first.

## Overview

Bobine is one Rust binary. It serves the web page and a small JSON API. The browser encrypts every paste before upload, and the key stays in the link after `#`. The server only stores encrypted bytes and a few facts about them: size, expiry, the burn flag and the passphrase flag.

## Routes

| Method | Path                       | Purpose                                                  |
| ------ | -------------------------- | -------------------------------------------------------- |
| GET    | `/`                        | the web page (`dist/index.html`)                         |
| GET    | `/{id}`                    | the same web page; the script reads the id from the path |
| GET    | `/assets/{file}`           | files from `dist/`, built into the binary                |
| GET    | `/favicon.ico`             | `dist/favicon.ico`                                       |
| GET    | `/apple-touch-icon.png`    | `dist/apple-touch-icon.png`                              |
| GET    | `/manifest.webmanifest`    | `dist/manifest.webmanifest`                              |
| GET    | `/robots.txt`              | `dist/robots.txt`                                        |
| GET    | `/llms.txt`                | `dist/llms.txt`, a short guide for AI agents             |
| GET    | `/health`                  | `200 ok`, as plain text                                  |
| GET    | `/api/config`              | the limits the page needs before it uploads              |
| POST   | `/api/pastes`              | create a paste                                           |
| GET    | `/api/pastes/{id}/meta`    | read a paste's facts without opening it                  |
| GET    | `/api/pastes/{id}`         | read the encrypted bytes; deletes a burn paste           |
| POST   | `/api/pastes/{id}/confirm` | confirm a new paste once the page has its link           |
| DELETE | `/api/pastes/{id}`         | delete a paste with its delete token                     |

An id is 10 characters of base62 (`[0-9A-Za-z]`), from a cryptographic random source.

The 5 root files (`favicon.ico`, `apple-touch-icon.png`, `manifest.webmanifest`, `robots.txt`, `llms.txt`) keep fixed names in `dist/`, without a hash, because browsers, crawlers and agents ask for them by name. All but the PNG get `.br` and `.gz` copies when compression makes them smaller, and all get `Cache-Control: public, max-age=300`.

### Config: `GET /api/config`

Response `200`:

```json
{ "max_size": 10485760, "allow_never": true, "create_token_required": false }
```

- `max_size`: the largest accepted body in bytes, after encryption and padding. The page checks the size before it encrypts.
- `allow_never`: when false, the page hides the "Never" option.
- `create_token_required`: when true, the page asks for the upload password before it creates a paste.

### Create: `POST /api/pastes?expires={seconds}&burn={0|1}&protected={0|1}`

- body: the encrypted bytes, `Content-Type: application/octet-stream`.
- `expires`: one of `3600`, `86400`, `604800` or `0`. `0` means never. Required.
- `burn`: `1` deletes the paste on its first read. Optional, default `0`.
- `protected`: `1` when the paste also needs a passphrase. Optional, default `0`. The server stores it only so the page can ask for the passphrase before a burn read.
- header `X-Read-Token`: the read token (see "Read token"). Required: missing or malformed gets `400`.
- header `X-Create-Token`: required only when `BOBINE_CREATE_TOKEN` is set. Missing or wrong gets `401`. Compared in constant time.

Errors, checked in this order: `401` (create token), `429` (rate limit, with a `Retry-After` header in seconds), `400` (bad query or read token), `413` (body over `BOBINE_MAX_SIZE`), `507` (storage cap reached), `400` (empty body).

Response `201`:

```json
{ "id": "a1B2c3D4e5", "delete_token": "<43 chars base64url>", "expires_at": 1797366400 }
```

`expires_at` is a Unix time in seconds, or `null` for never. It is the expiry the paste will have once confirmed. The server stores only a SHA-256 hash of `delete_token`, and only a SHA-256 hash of the read token.

A new paste starts as **pending**: meta and read answer `404` for it, and it expires 5 minutes after creation. The page must confirm it (next section) before it shows the link. So a paste whose creator never received the response, because the connection dropped or the page closed, is removed within 5 minutes. Pending pastes count towards the storage cap.

### Confirm: `POST /api/pastes/{id}/confirm`

Header `X-Delete-Token`. The server checks the token hash in constant time, clears the pending state and sets the chosen expiry, counted from the confirmation time. Response `204`. A missing or wrong token, or a paste that is gone, gets `404`. Confirming twice is harmless and also answers `204`. The page retries a failed confirm a few times; if it still fails, it shows an error and no link.

### Read token

The meta and read routes need header `X-Read-Token`. The server hashes it with SHA-256 and compares the result with the stored hash in constant time. A missing or wrong token gets `404`, exactly like a missing paste, and deletes nothing. So the id alone gives access to nothing, and a link with a wrong key cannot destroy a burn paste.

### Meta: `GET /api/pastes/{id}/meta`

Header `X-Read-Token`. Response `200`:

```json
{ "size": 2150, "burn": true, "protected": false, "created_at": 1797280000, "expires_at": 1797366400 }
```

This never deletes anything. The page calls it first, so it can warn before it opens a burn paste, and ask for the passphrase first when `protected` is true.

### Read: `GET /api/pastes/{id}`

Header `X-Read-Token`. Response `200` with the encrypted bytes as `application/octet-stream`. For a burn paste, the token check, the read and the delete happen in one statement, so only one reader can ever get the bytes.

### Delete: `DELETE /api/pastes/{id}`

Header `X-Delete-Token: <token>`. Response `204`, or `404` if the id or the token is wrong. The server compares the hashes in constant time.

### Errors

A missing or expired paste gets `404` on every route. An error body is JSON: `{ "error": "<short English sentence>" }`.

## Encrypted payload (browser side)

### Keys

- `L`: the link key, 32 random bytes. It goes in the link after `#`, as base64url without padding.
- read token: `SHA-256(UTF-8 "bobine-read-v1" || L)`, as base64url without padding (43 chars). It is one-way, so the server cannot recover `L`. The browser sends it on create, meta and read.
- encryption key `K`:
  - without a passphrase, `K = L`.
  - with a passphrase: `P = PBKDF2-SHA256(passphrase, salt, 600000 iterations, 32 bytes)`, with the passphrase normalised to NFC and encoded as UTF-8, and `salt` 16 random bytes. Then `K = HKDF-SHA256(ikm = L || P, salt = salt, info = UTF-8 "bobine-enc-v2", 32 bytes)`.
- the read token depends only on `L`, so the server check works the same with or without a passphrase.

### Plain envelope

1. A 4-byte big-endian length `n`, then `n` bytes of UTF-8 JSON, then the content bytes, then zero bytes of padding.
2. The JSON is `{ "v": 2, "size": 1234, "title": "...", "format": "text|markdown|code|file", "lang": "rust", "name": "notes.pdf", "mime": "application/pdf" }`. `v`, `size` and `format` are required. `size` is the content length in bytes, so the reader can drop the padding. For a file, the optional `note` field holds text written next to the file (UTF-8, at most 100,000 characters). Readers that do not know `note` ignore it, so older links stay valid.
3. Padding hides the exact size. Let `x` be the envelope length before padding. The bucket is `B = max(1024, 2^(ceil(log2(x)) - 3))`, and the padded length is `ceil(x / B) * B`. This adds at most 12.5%. If the padded upload would go over `max_size`, pad only up to the largest size that fits.

### Upload bytes

`0x02 (version) || flags (1 byte) || [salt (16 bytes), only when flags bit 0 is set] || IV (12 bytes) || AES-256-GCM ciphertext with tag`

- flags bit 0: passphrase. The other bits are 0.
- the IV is 12 random bytes. The version and flag bytes are passed to AES-GCM as additional authenticated data, so changing them breaks decryption.
- the page refuses any other version byte with a clear message.

Titles, formats, file names and sizes are inside the encryption, so the server never sees them. It sees only the padded size.

## Settings (environment variables)

| Name                        | Default              | Meaning                                                                                                                                                                        |
| --------------------------- | -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `BOBINE_ADDR`               | `0.0.0.0:8080`       | listen address                                                                                                                                                                 |
| `BOBINE_DATA`               | `./data`             | folder for the SQLite database                                                                                                                                                 |
| `BOBINE_MAX_SIZE`           | `10485760` (10 MiB)  | largest accepted body, in bytes                                                                                                                                                |
| `BOBINE_ALLOW_NEVER`        | `true`               | accept `expires=0`                                                                                                                                                             |
| `BOBINE_MAX_STORAGE`        | `1073741824` (1 GiB) | total size of all stored pastes; `0` means no cap. Over it, create gets `507`                                                                                                  |
| `BOBINE_CREATE_TOKEN`       | empty                | when set, creating a paste needs this value in `X-Create-Token`. Reading never needs it. Use printable ASCII only, with no space at the start or end                           |
| `BOBINE_CREATE_RATE`        | `60`                 | pastes one IP address can create per hour; `0` turns the limit off                                                                                                             |
| `BOBINE_REQUEST_RATE`       | `600`                | requests one IP address can make per minute, on every route; `0` turns the limit off                                                                                           |
| `BOBINE_TRUST_PROXY`        | `0`                  | number of reverse proxies in front of Bobine. With `1`, the client IP is the last address in `X-Forwarded-For`. With `0`, the socket address is used and the header is ignored |
| `BOBINE_PUBLIC_URL`         | empty                | the public base URL, such as `https://bin.example.com`. When set, the page gets a canonical link and full URLs for the link preview image                                      |
| `BOBINE_ORIGIN_TRIAL_TOKEN` | empty                | a Chrome origin trial token. When set, `GET /` and `GET /{id}` send it as `Origin-Trial`, which turns on WebMCP for visitors in Chrome. Printable ASCII only, no spaces        |

Rate limit state lives in memory, with a fixed maximum number of tracked addresses, so it cannot grow without bound.

## Timeouts

- headers must arrive within 10 seconds. This also closes a kept-alive connection that stays idle for 10 seconds.
- the whole request, body included, must arrive within 120 seconds of its headers. A late body gets `408` and the connection closes. The paste is not stored.
- once the body has arrived, the server always finishes the request. A slow database never turns a stored paste into a `408`.
- a write to the client that makes no progress for 30 seconds closes the connection. A client that stops reading cannot keep its connection open.
- at most 1024 connections are open at once; more wait in the listen queue.
- at most 32 connections are open at once from one address (one /64 for IPv6). The server closes a 33rd connection at once. This cap is off when `BOBINE_TRUST_PROXY` is above 0, because then every connection comes from the proxy.
- at shutdown, open requests get 10 seconds to finish. Then the server closes the rest.

## Headers on every response

- `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types bobine dompurify`
- `Referrer-Policy: no-referrer`, so the key after `#` never leaks through a referrer.
- `X-Content-Type-Options: nosniff`
- `Strict-Transport-Security: max-age=63072000; includeSubDomains`. Browsers ignore it over plain HTTP, so it is safe on `localhost`.
- `Cross-Origin-Opener-Policy: same-origin`
- `Cross-Origin-Resource-Policy: same-origin`
- `Permissions-Policy: camera=(), microphone=(), geolocation=(), payment=(), usb=(), clipboard-read=()`
- `Cache-Control: no-store` on every `/api/` response.
- `X-Robots-Tag: noindex, nofollow` on `/{id}` and on every `/api/` response. Only `/` may be indexed.

Because of this policy, the page has no inline script and no inline style, and every write of HTML into the page goes through a Trusted Types policy named `bobine` (or DOMPurify's own policy, `dompurify`).

## Search engines and link previews

- `robots.txt` allows only the home page, its assets and `llms.txt`: `User-agent: *`, `Allow: /$`, `Allow: /assets/`, `Allow: /llms.txt`, `Disallow: /`.
- the page has a `description` meta tag, Open Graph and Twitter card tags, `theme-color` for light and dark, and a link to the manifest.
- the preview is the same for every paste. A shared link never shows a title or any content.
- the preview image is `dist/og.png`, 1200 × 630, referenced as `/assets/og.png` with a fixed name.
- the build writes the comment `<!--bobine:public-->` in `<head>`. When `BOBINE_PUBLIC_URL` is set, the server replaces it at startup with `<link rel="canonical" href="{url}/">`, `<meta property="og:url" content="{url}/">` and `<meta property="og:image" content="{url}/assets/og.png">`, plus the Twitter image tag. When it is not set, the comment stays and no absolute URL is written.

## WebMCP (experimental)

WebMCP is an experimental Chrome API. It lets an AI agent in the browser call tools that a page registers. Chrome offers it from version 149 in an origin trial, or with the flag `chrome://flags/#enable-webmcp-testing`.

- the page checks `'modelContext' in document`. Without it, nothing changes and the tool code is never fetched.
- with it, the page lazily imports `ui/webmcp.ts` once `/api/config` has answered, and registers 2 tools with `document.modelContext.registerTool`. An `AbortController` signal is kept, so aborting it removes both tools.
- the tools add no visible text, and need no CSP change. The `tools` Permissions-Policy defaults to `self`, and our `Permissions-Policy` header leaves it alone.
- a tool error is thrown as an `Error` with a short English message.

### `create_paste`

Annotations: `consequentialHint: true`, so the browser can ask the user to confirm.

Input schema (JSON Schema, `additionalProperties: false`):

| Field        | Type    | Default | Meaning                                                                          |
| ------------ | ------- | ------- | -------------------------------------------------------------------------------- |
| `text`       | string  |         | without `file`: required, not blank. With `file`: the file's note, optional      |
| `file`       | object  |         | a file to share: `name` and `base64` required, `mime` optional (see below)       |
| `title`      | string  |         | at most 120 characters. A Markdown paste without one takes its first `#` heading |
| `format`     | enum    | `auto`  | `auto`, `text`, `markdown` or `code`. `auto` uses the editor's own guess         |
| `expires`    | enum    | `1d`    | `1h`, `1d`, `1w` or `never`. `never` is refused when `allow_never` is false      |
| `burn`       | boolean | `false` | delete on first read                                                             |
| `passphrase` | string  |         | optional second secret                                                           |

`file` is `{ "name": string, "mime": string, "base64": string }`, with `required: ["name", "base64"]` and `additionalProperties: false`. `base64` is the raw bytes in standard base64 with padding. `mime` defaults to `application/octet-stream`.

With `file`, the tool builds the same envelope as the editor for a binary file: `format: "file"`, `name`, `mime`, `size`, `title` (the given title, or the file name) and `note` when `text` is not blank. `format` is ignored. Unlike the editor, it never opens a text-like file (such as `.md`) as text: a file stays a file, so the reader gets a Download button with the original bytes.

Output: `{ "link": "https://bin.example.com/{id}#{key}", "expires_at": "2026-12-16T10:00:00.000Z", "burn": false, "protected": false }`. `expires_at` is ISO 8601, or `null` for never.

Rules:

- it calls the page's own create path (`upload()` in `app.ts`): same envelope, padding, encryption, read token, create and confirm. A paste made by the tool cannot be told apart from one made in the editor.
- it never reads or changes the editor, and never changes the screen.
- it checks `max_size` before it encrypts, like the editor. For a file, it first refuses a `base64` string longer than `ceil(max_size / 3) * 4` without decoding it, then decodes strictly: any character outside the standard alphabet, a space, or missing padding gets an error.
- it never accepts the upload password. When `create_token_required` is true and the user has not entered the password in the page, or the server refuses the saved one, it returns an error asking the user to enter it in the page.
- errors cover: neither text nor file, invalid base64, a note over 100,000 characters, bad input, too large (before upload or `413`), `never` not allowed, upload password needed, `429` (with the `Retry-After` delay), `507`, a network error, a failed confirm, and any other server refusal.

### `read_current_paste`

Annotations: `readOnlyHint: true`, `untrustedContentHint: true`. No input.

- for text, Markdown or code: `{ "title", "format", "lang", "text" }`. `title` and `lang` may be `null`.
- for a file: `{ "title", "format": "file", "name", "mime", "size", "note" }`. It never returns the file bytes.
- it returns only a paste already decrypted and shown on screen. On the editor, the passphrase screen, the burn warning or an error screen, it returns an error that asks the user to open the paste first.
- it never fetches, opens or burns a paste.

### Origin trial

`BOBINE_ORIGIN_TRIAL_TOKEN` adds the `Origin-Trial` header to the HTML pages only, not to the API, assets or root files. A token is tied to one origin, so each server needs its own. An invalid value stops the server at start-up.

## Languages

The page exists in English (`en`), French (`fr`) and Spanish (`es`).

- the build writes one page per language: `dist/index.html` (English), `dist/index.fr.html` and `dist/index.es.html`, each with its own static text, `<html lang>`, description and preview text. Each has the `<!--bobine:public-->` marker.
- on `GET /` and `GET /{id}`, the server picks the page:
  1. cookie `bobine_lang` with value `en`, `fr` or `es`, when present and valid.
  2. otherwise the best match in `Accept-Language`, by q value, on the primary subtag (`fr-CA` counts as `fr`). Ties keep the header order.
  3. otherwise English.
- these responses add `Content-Language` and `Vary: Accept-Language, Cookie`.
- `BOBINE_PUBLIC_URL` injection applies to all 3 pages.
- the page sets the cookie when the user picks a language: `bobine_lang=fr; Path=/; Max-Age=31536000; SameSite=Lax; Secure` (without `Secure` on plain HTTP). It holds only the language code.
- text created by the script (messages, expiry phrases, buttons that change) comes from a dictionary per language, chosen from `<html lang>`.
