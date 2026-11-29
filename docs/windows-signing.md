# Windows code signing (FraglinkSetup and the app installer)

The website download button will eventually serve **FraglinkSetup.exe**, a tiny stub that rarely changes. Browsers and SmartScreen learn to trust a signed stub; the full Fraglink installer can keep updating underneath it.

This repo is ready to sign both files in CI. Nothing is signed until you add certificate secrets. The CI step is skipped when those secrets are empty, so everyday builds stay unsigned and green.

Do not flip the public download link to the stub, and do not publish a signed release, until you say so.

## What to give us once the Certum OV cloud cert arrives

The CI path is built around a **.pfx / .p12** file and its password, which GitHub Actions can use with `signtool`. That is the usual way to sign automatically.

Please send (or store in GitHub Actions secrets on `Lucrona/fraglink`, never in the repo):

1. **`WINDOWS_SIGNING_PFX`** — the certificate as a .pfx or .p12, Base64-encoded (PowerShell: `[Convert]::ToBase64String([IO.File]::ReadAllBytes('code-sign.pfx'))`).
2. **`WINDOWS_SIGNING_PFX_PASSWORD`** — the password for that file.
3. Optional **`WINDOWS_SIGNING_TIMESTAMP_URL`** — defaults to Certum's timestamp server, `http://time.certum.pl`.

If Certum's cloud / SimplySign product does **not** let you export a .pfx and only signs through their app or a cloud API, tell us which of these you were given:

- SimplySign Desktop (usually needs a Windows machine or self-hosted runner with their app signed in), or
- a cloud signing API / client tools and the login they issued.

We can wire that up as a follow-up; the PFX path above is already in CI and needs no code change once the two secrets are set. After the first signed CI run, check that:

- `FraglinkSetup.exe` and the NSIS `*-setup.exe` show a valid signature (Properties → Digital Signatures, publisher should be your organisation name).
- `setup.json` has `"signed": true` and a SHA-256 that matches the **signed** installer (the hash is taken after signing).

## What the CI step does

`scripts/sign-windows.ps1` runs on the Windows job after the stub and the NSIS installer are built. If `WINDOWS_SIGNING_PFX` is missing, it prints a skip message and exits 0. If the secret is present, it decodes the PFX and signs each exe with SHA-256 and a timestamp.

`setup.json` (the stub's manifest) is written after that, so the checksum is of the file we actually publish.

## Why the stub exists

The full installer changes with every app release, so a newly signed file starts with no SmartScreen reputation. The stub's job is to stay the same file for a long time, keep its reputation, and always fetch the current installer (HTTPS, SHA-256 check, and Authenticode too once `signed` is true).
