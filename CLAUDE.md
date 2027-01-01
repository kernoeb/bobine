# Bobine

Bobine is a small self-hosted end-to-end encrypted pastebin. The Rust server stores only encrypted bytes, and a TypeScript frontend encrypts and decrypts in the browser.

## Layout

- `src/`: the Rust server. `lib.rs` has routes and config, `limit.rs` rate limits and client IP, `db.rs` SQLite, `assets.rs` embedded files, `main.rs` start-up and `healthcheck`.
- `ui/`: the frontend. Strict TypeScript and CSS, no framework. `app.ts` is the app, `md.ts` Markdown, `tt.ts` the Trusted Types policy, `entity.ts` a replacement for an npm module, `theme.ts` the theme script (built on its own, so it blocks first paint), `webmcp.ts` the experimental WebMCP tools (imported only when the browser has the API), `dom.d.ts` the browser APIs that TypeScript's DOM library lacks.
- `ui/i18n/`: one dictionary per language (`en.ts`, `fr.ts`, `es.ts`). `en.ts` defines the `Dict` type, and the other two must match it, so a missing or extra key fails `bun check`. The build writes one page per language: `dist/index.html`, `index.fr.html`, `index.es.html`.
- `ui/static/`: files served by fixed name (favicon, apple-touch-icon, manifest, robots.txt, llms.txt, icons, `og.png`).
- `package.json`, `bun.lock`: the page libraries (micromark, DOMPurify, speed-highlight). There is no `ui/vendor/`.
- `tsconfig.json`: strict type-check settings for `ui/`. Bun builds the code, and `bun check` only checks it.
- `bunfig.toml`: the `bun fmt` settings. `ui/index.html` and the Rust code are not formatted by it.
- `scripts/build-ui.ts`: builds `ui/` into `dist/` with lazy chunks, `.br` and `.gz` copies, and `dist/LICENSES.txt`.
- `scripts/dev.ts`: `bun dev`. Runs the server and rebuilds `ui/` after each save. It does not watch `src/`.
- `build.rs`: needs `dist/` and fails with a clear message if it is missing.
- `tests/`: `api.rs`, `assets.rs`, `server.rs`. `tests/fixtures/dist/` is a small built page.
- `site/`: the public website, https://getbobine.pages.dev, on Cloudflare Pages. `bun site/build.ts` writes one page per language from `texts.ts`. `public/_worker.js` picks the language and relays Plausible. It is deployed by hand, not by CI: `cd site && bunx wrangler pages deploy public --project-name getbobine --branch main`.
- `docs/api.md`: the API and data format. `docs/mockup.html`: the approved design.
- `compose.yaml`, `SECURITY.md`, `README.md`: user documentation.

## The contract

`docs/api.md` is the contract between `src/` and `ui/`. When an API changes, change that file first, then both sides.

## Commands

```sh
bun install && bun scripts/build-ui.ts       # build ui/ into dist/
bun dev                                      # build ui/, run the server, rebuild ui/ on save (--open opens the browser)
bun check                                    # type-check ui/, must report no errors
bun fmt                                      # format ui/, scripts/, config and Markdown (see bunfig.toml)
bun fmt --check                              # fail if a file needs formatting
cargo build --release                        # binary in target/release/bobine
cargo run                                    # serves on 0.0.0.0:8080, data in ./data
cargo test                                   # uses the test-ui feature, no Bun needed
cargo clippy --all-targets -- -D warnings
cargo fmt --check
docker build -t bobine .
```

## Hard rules

- No inline script or style in `ui/`. The CSP allows only files from `'self'`.
- Every HTML write goes through the Trusted Types policy `bobine` (`ui/tt.ts`). The CSP blocks raw `innerHTML`.
- A new npm dependency must not write `innerHTML` directly. Check its browser build. If it does, replace it in the build, as `entity.ts` does.
- The payload format and key derivation in `docs/api.md` must not change without a new version byte.
- The frontend never sends the key, passphrase, title, format or file name to the server.
- The burn read must stay one atomic statement that also checks the read hash.
- No per-request logging. Log start-up, shutdown and cleanup only.
- Keep the base page small. Load libraries lazily, only when a paste needs them.
- Design is black, white and grey only. No accent colour. Check `docs/mockup.html` before you change the look.
- `build-ui.ts` fails if a built URL points outside `/assets/`. Keep it that way.
- The first paint must equal the final screen. `theme.ts` sets `data-boot` before paint, and `index.html` already holds the editor state. Do not move visible UI into script-only rendering.
- French UI text must be approved by the user before it ships. Load the `unslop` skill and run its checker first. A paste is « document », a passphrase « phrase secrète »; French uses « vous », Spanish « tú ».
- The footer has 3 layouts by container width in `ui/style.css`: one row, a 2-row grid (761 to 1000 px), and a mobile grid (760 px and below). The user cares about exact alignment. After any footer change, measure the edges in a browser at each width.

## Dependencies

Before you add a dependency, check its newest version. Use one that is at least 2 days old. Pin exact versions in `package.json`.

## Writing style

Write docs, comments and UI strings in plain British English. Use short sentences, active voice and everyday words. Put the key point first. No em dashes, no marketing words.
