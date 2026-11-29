# Windows code signing (FraglinkSetup and the app installer)

The website download button will eventually serve **FraglinkSetup.exe**, a tiny stub that rarely changes. Browsers and SmartScreen learn to trust a signed stub; the full Fraglink installer can keep updating underneath it.

CI can sign `fraglink.exe`, the NSIS installer, and `FraglinkSetup.exe`. Nothing is signed until you add Azure Artifact Signing (preferred) or a PFX fallback. If those secrets and variables are empty, the step is skipped and everyday builds stay unsigned and green.

Do not flip the public download link to the stub, and do not publish a signed release, until you say so.

## Azure Artifact Signing (recommended)

Trusted Signing is now called Artifact Signing. CI uses the official `azure/artifact-signing-action` (the old name was `azure/trusted-signing-action`) and signs in with GitHub OIDC, so you should not need a client secret.

### 1. App registration and federated credential

1. In the [Azure portal](https://portal.azure.com), open **Microsoft Entra ID** → **App registrations** → **New registration**.
2. Name it something like `fraglink-github-signing`. Leave **Accounts in this organizational directory only**. Click **Register**.
3. On the Overview page, copy **Application (client) ID** and **Directory (tenant) ID**.
4. Still in that app, open **Certificates & secrets** → **Federated credentials** → **Add credential**.
5. Choose **GitHub Actions deploying Azure resources**. Organization: `Lucrona`. Repository: `fraglink`. Leave the audience as `api://AzureADTokenExchange`.
6. Add one credential for each way CI runs, or signing will fail on that kind of run once the GitHub variables are set:
   - Entity type **Pull request** (most of our Windows CI is on PRs).
   - Entity type **Branch**, branch `main`.
   - Entity type **Tag**, if you publish from `v*` tags. For a `workflow_dispatch` run, Azure uses the branch you started it on (`wow-played` or `main`), so add that branch too if you need it.
7. Name them and click **Add**. You do not need a client secret if you do this.

### 2. Give the app permission to sign

1. Open your **Artifact Signing** account (search for **Artifact Signing Accounts**).
2. **Access control (IAM)** → **Add** → **Add role assignment**.
3. Select **Artifact Signing Certificate Profile Signer** → **Next**.
4. Assign access to **User, group, or service principal**. Click **+ Select members** and search for the app name (`fraglink-github-signing`). Only users show up until you search. Select it, then **Review + assign**.

### 3. Values to put in GitHub

On `Lucrona/fraglink`: **Settings** → **Secrets and variables** → **Actions**.

Store these as **variables** (they are IDs and names, not passwords). CI also accepts them as secrets if you would rather hide them:

| Variable | Where to copy it |
| --- | --- |
| `AZURE_CLIENT_ID` | App registration Overview, **Application (client) ID** |
| `AZURE_TENANT_ID` | App registration Overview, **Directory (tenant) ID** |
| `AZURE_SUBSCRIPTION_ID` | **Subscriptions**, the Subscription ID that holds the Artifact Signing account |
| `AZURE_ARTIFACT_SIGNING_ENDPOINT` | Artifact Signing account Overview, **Account URI**. It looks like `https://weu.codesigning.azure.net/` and must match the account's region. |
| `AZURE_ARTIFACT_SIGNING_ACCOUNT` | The Artifact Signing account name |
| `AZURE_ARTIFACT_SIGNING_PROFILE` | The certificate profile name under that account |

If federated credentials are not an option, create a client secret on the app (**Certificates & secrets** → **New client secret**) and store it as the GitHub secret `AZURE_CLIENT_SECRET`. CI will use that instead of OIDC. A federated credential is the better default.

Re-run the Windows job after the values are in place. No code change is needed. On the first signed run, check that:

- `fraglink.exe`, the NSIS `*-setup.exe`, and `FraglinkSetup.exe` show a valid signature (Properties → Digital Signatures; the publisher should be your organisation name).
- `setup.json` has `"signed": true` and a SHA-256 that matches the **signed** installer (the hash is taken after signing).

## PFX fallback

The older path is still there if you have a `.pfx` / `.p12` instead. Put these in GitHub **secrets** (never in the repo):

1. **`WINDOWS_SIGNING_PFX`** — the certificate as a .pfx or .p12, Base64-encoded (PowerShell: `[Convert]::ToBase64String([IO.File]::ReadAllBytes('code-sign.pfx'))`).
2. **`WINDOWS_SIGNING_PFX_PASSWORD`** — the password for that file.
3. Optional **`WINDOWS_SIGNING_TIMESTAMP_URL`** — defaults to Certum's timestamp server, `http://time.certum.pl`. Azure signing uses Microsoft's timestamp server instead.

CI prefers Azure Artifact Signing when that is configured, and only uses the PFX if Azure is not.

## What the CI step does

`scripts/signing-plan.ps1` picks a mode after the stub, the app exe, and the NSIS installer are built: Azure with OIDC, Azure with a client secret, PFX, or skip. Fork PRs are always skipped. `setup.json` is written afterwards, so the checksum is of the file we actually publish.
