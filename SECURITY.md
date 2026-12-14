# Security policy

## Report a vulnerability

Open a private security advisory on the GitHub repository (Security tab, then "Report a vulnerability"). Do not open a public issue for a vulnerability.

Please include the steps to reproduce it and the version or commit you tested.

## Supported versions

Only the latest version gets fixes.

## Threat model

- the server stores encrypted bytes. It cannot read titles, formats, file names or content.
- the server sees the padded size, the creation and read times, the expiry, the burn flag, the passphrase flag and IP addresses.
- the link key after `#` is never sent to the server. Anyone with the full link can read the paste.
- a passphrase adds a second secret that is never in the link. A leaked link alone cannot open a protected paste.
- Bobine does not protect against a compromised browser or device, a malicious browser extension, or someone who copies a paste after opening it.
- Bobine does not recover lost links or forgotten passphrases.

## Main protections

- AES-256-GCM encryption in the browser, with the format version and flags as authenticated data.
- a read token, a SHA-256 hash of the link key, so the id alone opens nothing and a wrong key cannot burn a paste.
- hashed read and delete tokens, compared in constant time.
- an optional passphrase, derived with PBKDF2-SHA256 (600,000 iterations) and HKDF-SHA256.
- size padding, at most 12.5%, to hide the exact paste size.
- a strict Content Security Policy with Trusted Types, and no inline script or style.
- `Referrer-Policy: no-referrer`, so the key never leaks through a referrer.
- `X-Robots-Tag: noindex` on paste pages, and link previews that never show paste content.
- rate limits per IP address, a storage cap, a size limit and request timeouts.
- an optional upload password, `BOBINE_CREATE_TOKEN`.
- no per-request logging.

The exact format is in [docs/api.md](docs/api.md).
