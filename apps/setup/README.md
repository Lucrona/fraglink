# FraglinkSetup (website stub)

A small Windows program for the download button. It asks where to put Fraglink, fetches the latest full installer from `https://playfraglink.com/updates/`, checks the SHA-256 in `setup.json`, then runs the NSIS installer silently with `/S /D=…` for the chosen folder. After that it offers “Got an account? Sign in in the app” or “Create account”, which opens `https://playfraglink.com/signup` in the browser. There is no sign-up form in the stub, so the stub can stay the same file for a long time.

The public Download button is **not** pointed at this file until Lucrona says so. See `docs/windows-signing.md` for the certificate secrets that turn on Authenticode signing in CI.

## Build

```sh
cargo build --release -p fraglink-setup --target x86_64-pc-windows-msvc   # on Windows / in CI
# or, from Linux:
cargo build --release -p fraglink-setup --target x86_64-pc-windows-gnu
```

The exe is `FraglinkSetup.exe`. Hidden flags for QA: `--cli`, `--dry-run`, `--manifest URL`, `--install-dir DIR`, `--installer FILE`, `--sha256 HEX`, `--preview location|progress|error|account`.
