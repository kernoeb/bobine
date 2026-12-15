<p align="center"><img src="ui/logo.svg" alt="Bobine logo" width="96"></p>

<h1 align="center">Bobine</h1>

<p align="center">
  <img src="https://img.shields.io/badge/licence-MIT-111111?style=flat-square&labelColor=555555" alt="Licence: MIT">
  <img src="https://img.shields.io/badge/rust-1.99-111111?style=flat-square&labelColor=555555" alt="Rust 1.99">
  <img src="https://img.shields.io/badge/encryption-AES--256--GCM-111111?style=flat-square&labelColor=555555" alt="Encryption: AES-256-GCM">
  <img src="https://img.shields.io/badge/docker%20image-2.8%20MB-111111?style=flat-square&labelColor=555555" alt="Docker image: 2.8 MB">
  <img src="https://img.shields.io/badge/idle%20RAM-~1%20MiB-111111?style=flat-square&labelColor=555555" alt="Idle RAM: about 1 MiB">
</p>

Bobine is a small, self-hosted pastebin where your browser encrypts each paste before it leaves, so the server cannot read it.

The name is French for a spool of thread, which is also the logo. And every pastebin needs a bin: bo**bin**e.

<p align="center"><img src="docs/screenshot.png" alt="The Bobine editor in light mode, and a Markdown paste open in dark mode" width="900"></p>

- Your browser encrypts the paste with AES-256-GCM before upload.
- The key stays after the `#` in the link. Browsers never send it to the server.
- You can add a passphrase. Then the link alone cannot open the paste.
- The server stores only encrypted bytes, the padded size, the expiry time, the burn flag and the passphrase flag.
- Padding hides the exact size of a paste.
- A paste can burn after the first read, or expire after 1 hour, 1 day or 7 days. Never expiring is also possible.
- You can paste text, Markdown and code, or attach a file.
- The page is in English, French and Spanish. It follows your browser's language, and a selector in the header lets you switch.
- You can protect uploads with a password, and set limits on size, total storage and request rate.
- A shared link shows the same preview for every paste, never a title or any content. Paste pages ask search engines not to index them.
- The page has no inline script or style. A strict Content Security Policy and Trusted Types guard every write of HTML.
- The server is one static Rust binary with an embedded SQLite database.
- The Docker image is built `FROM scratch`.

## How it works

1. The browser makes a random 256-bit link key and encrypts the paste. The title, format and file name are inside the encrypted data.
2. The browser pads the data to hide its exact size.
3. The browser sends the encrypted bytes and a read token. The read token is a one-way SHA-256 hash of the link key.
4. The server answers with an id and a delete token. It stores only a hash of each token.
5. You share `https://your-host/{id}#{key}`. The key is the part after `#`.

About the tokens:

- the read token means the id alone gives access to nothing. A link with a wrong key gets `404` and cannot destroy a burn paste. The server cannot recover the key from the token.
- the delete token lets you delete a paste before it expires.

About the passphrase:

- it is optional. The browser derives a second secret from it with PBKDF2-SHA256 (600,000 iterations), then combines it with the link key through HKDF-SHA256.
- the passphrase never leaves your browser. The server only stores a flag, so the page can ask for it before a burn read.

See [docs/api.md](docs/api.md) for the routes, the token rules, the padding and the exact encryption format.

## Languages

Bobine speaks English, French and Spanish:

- the server picks the page language from a `bobine_lang` cookie, then from your browser's `Accept-Language`, then falls back to English.
- the page is already in the right language at the first paint. The build writes one page per language: `index.html`, `index.fr.html` and `index.es.html`.
- the language selector in the header saves your choice in the cookie for one year. The cookie holds only the language code.
- each language has one dictionary in `ui/i18n/` (`en.ts`, `fr.ts`, `es.ts`), with the same keys. `bun check` and the build fail if a key is missing.

## WebMCP (experimental)

WebMCP is an experimental Chrome API that lets an AI agent in your browser use tools a page offers. When the browser has it, Bobine offers 2 tools:

- `create_paste`: encrypts and uploads text or a file (as base64, with an optional note) through the page's own create path, and returns the link. The browser can ask you to confirm first. It never takes the upload password from the agent: you enter it in the page.
- `read_current_paste`: returns the paste you have already opened on screen. It never opens or burns a paste for the agent.

Browsers without WebMCP see no change and never download the tool code. The site also serves [`/llms.txt`](ui/static/llms.txt), a short guide for agents.

Chrome turns WebMCP on with the flag `chrome://flags/#enable-webmcp-testing`, or for all visitors through an origin trial:

1. register your origin, such as `https://bin.example.com`, for the WebMCP origin trial in the [Chrome origin trials console](https://developer.chrome.com/origintrials/).
2. set `BOBINE_ORIGIN_TRIAL_TOKEN` to the token. Bobine sends it as an `Origin-Trial` header on its pages.

The token only works on the origin you registered. Keep it in your deployment settings, and do not commit it. The API and tools may change while the trial runs. See [docs/api.md](docs/api.md#webmcp-experimental) for the schemas and safety rules.

## Run with Docker

The image is published for amd64 and arm64 at `ghcr.io/kernoeb/bobine`. Start it with a named volume for the database:

```sh
docker run -d --name bobine -p 8080:8080 -v bobine-data:/data ghcr.io/kernoeb/bobine:latest
```

Tags:

- `latest` and `main`: the latest commit on `main`.
- `sha-<commit>`: one build per commit.
- `0.1.0` and `0.1`: releases, from version tags such as `v0.1.0`.

To build the image yourself instead, run `docker build -t bobine .` in this folder.

Open `http://localhost:8080`.

[compose.yaml](compose.yaml) is a hardened example. It uses a read-only root file system, drops all capabilities and keeps the database in a named volume:

```sh
docker compose up -d
```

The image runs as user `10001` and has a built-in health check (`/bobine healthcheck`). Use a named volume. A fresh named volume copies the `/data` folder with the right owner. A bind mount needs the same owner, `10001:10001`.

## Configuration

Set these environment variables. The Docker image sets `BOBINE_DATA=/data` and `BOBINE_ADDR=0.0.0.0:8080`.

| Name                        | Default              | Meaning                                                                                                                             |
| --------------------------- | -------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `BOBINE_ADDR`               | `0.0.0.0:8080`       | listen address                                                                                                                      |
| `BOBINE_DATA`               | `./data`             | folder for the SQLite database                                                                                                      |
| `BOBINE_MAX_SIZE`           | `10485760` (10 MiB)  | largest accepted upload, in bytes, after encryption and padding                                                                     |
| `BOBINE_ALLOW_NEVER`        | `true`               | allow pastes that never expire (`true` or `false`)                                                                                  |
| `BOBINE_MAX_STORAGE`        | `1073741824` (1 GiB) | total size of all stored pastes. `0` means no cap. Over it, creating a paste fails with `507`                                       |
| `BOBINE_CREATE_TOKEN`       | empty                | when set, creating a paste needs this password. Reading never needs it. Use printable ASCII only, with no space at the start or end |
| `BOBINE_CREATE_RATE`        | `60`                 | pastes one IP address can create per hour. `0` turns the limit off                                                                  |
| `BOBINE_REQUEST_RATE`       | `600`                | requests one IP address can make per minute. `0` turns the limit off                                                                |
| `BOBINE_TRUST_PROXY`        | `0`                  | number of reverse proxies in front of Bobine. See below                                                                             |
| `BOBINE_PUBLIC_URL`         | empty                | public base URL, such as `https://bin.example.com`. Used for the canonical link and the link preview image                          |
| `BOBINE_ORIGIN_TRIAL_TOKEN` | empty                | Chrome origin trial token for WebMCP, sent on the HTML pages. See [WebMCP](#webmcp-experimental)                                    |

An empty value uses the default. The server stops at start-up if a value is invalid. An expired paste gets a `404` at once, and the server deletes it from the database within a minute.

The server closes a connection if the headers take more than 10 seconds, or a whole request takes more than 120 seconds. It accepts at most 1024 connections at once.

## Behind a reverse proxy

Serve Bobine over HTTPS. The browser only offers WebCrypto, which does the encryption, on secure pages. HTTPS and `localhost` count as secure. A plain `http://` address on another host does not, and the page cannot encrypt there.

Keep these points in mind:

- set `BOBINE_TRUST_PROXY=1` when one proxy sits in front. Without it, every request seems to come from the proxy, so the rate limits count all users together. With `1`, Bobine reads the client address from `X-Forwarded-For`. Set it only when a proxy you control adds that header.
- behind Cloudflare and one more proxy (such as Traefik), set `BOBINE_TRUST_PROXY=2`, and make that proxy trust Cloudflare's IP ranges (`forwardedHeaders.trustedIPs` in Traefik). Otherwise it replaces the visitor's address with Cloudflare's. In Cloudflare, turn off email obfuscation and Rocket Loader for this host: they inject scripts that the CSP blocks.
- set `BOBINE_PUBLIC_URL` to your public address. Then link previews show the Bobine image with full URLs.
- set your proxy body limit to at least `BOBINE_MAX_SIZE`.
- pass the security headers through. The server sets a Content Security Policy, `Referrer-Policy: no-referrer` and `X-Content-Type-Options: nosniff`.
- logging full URLs is safe for the key. The browser never sends the part after `#`. The id and the time still appear in logs.

For a personal server, set `BOBINE_CREATE_TOKEN`. Only people who know it can create pastes. Anyone with a link can still read that paste.

## Limits and caveats

- Anyone who holds the full link can read the paste. Without a passphrase, the link is enough. Send it over a channel you trust.
- Browser extensions can read the page, so they can see the key. Use a browser you trust.
- The server sees the padded size, the creation and read times, the expiry, whether a paste burns, whether it has a passphrase, and IP addresses. Your proxy logs can show them too.
- A lost link cannot be recovered. Nobody, including you, can decrypt a paste without its key.
- A forgotten passphrase cannot be recovered either.
- Burn after reading protects the server copy. It cannot stop someone who already opened the paste from copying it.
- Safari does not have the native Sanitizer API (`setHTML`). In that browser, Markdown goes through the DOMPurify library instead.
- Third-party code is bundled into lazy chunks of the page. Its licences are in `dist/LICENSES.txt` after a build.

## Build from source

You need Rust and [Bun](https://bun.sh). The binary embeds the built page from `dist/`, and the build fails if `dist/` is missing.

```sh
bun install
bun scripts/build-ui.ts
cargo build --release
```

The binary is `target/release/bobine`. Run it with no argument to start the server.

`bun scripts/build-ui.ts` bundles `ui/` and the libraries from `package.json` into `dist/`, with `.br` and `.gz` copies of each text file.

## Development

```sh
bun dev                                      # runs the server, rebuilds ui/ after each save
cargo run                                    # serves on 0.0.0.0:8080, data in ./data
cargo test                                   # no Bun needed
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Tests use the `test-ui` feature, which embeds `tests/fixtures/dist/` instead of `dist/`. `bun dev` shows the link to the page, and `bun dev --open` also opens it in your browser. It rebuilds `ui/` when you save, then you reload the page. Restart it after you change `src/`. With `cargo run`, run `bun scripts/build-ui.ts` again after you change `ui/`. See [SECURITY.md](SECURITY.md) to report a vulnerability.

## Licence

MIT. See [LICENSE](LICENSE).
