# Decide how (or whether) to Authenticode-sign Fraglink Windows binaries.
# Writes GitHub Actions outputs: mode, signed, files, nsis, stub, app.
# mode is azure-oidc | azure-secret | pfx | skip. Never prints secrets.
$ErrorActionPreference = "Stop"

function Has([string]$Value) {
    -not [string]::IsNullOrWhiteSpace($Value)
}

$nsis = Get-ChildItem -Path "target/release/bundle/nsis/*-setup.exe" -ErrorAction SilentlyContinue |
    Select-Object -First 1
$stub = Get-Item -Path "target/release/FraglinkSetup.exe" -ErrorAction SilentlyContinue
$app = Get-Item -Path "target/release/fraglink.exe" -ErrorAction SilentlyContinue

if (-not $nsis -or -not $stub -or -not $app) {
    throw "signing-plan: missing the NSIS installer, FraglinkSetup.exe, or fraglink.exe"
}

$nsisPath = $nsis.FullName
$stubPath = $stub.FullName
$appPath = $app.FullName
$fileList = "$appPath`n$nsisPath`n$stubPath"

$eventName = [string]$env:GITHUB_EVENT_NAME
$headRepo = [string]$env:PR_HEAD_REPO
$baseRepo = [string]$env:GITHUB_REPOSITORY
$isForkPr = $eventName -eq "pull_request" -and (Has $headRepo) -and ($headRepo -ne $baseRepo)

$endpoint = [string]$env:AZURE_ARTIFACT_SIGNING_ENDPOINT
$account = [string]$env:AZURE_ARTIFACT_SIGNING_ACCOUNT
$profile = [string]$env:AZURE_ARTIFACT_SIGNING_PROFILE
$client = [string]$env:AZURE_CLIENT_ID
$tenant = [string]$env:AZURE_TENANT_ID
$subscription = [string]$env:AZURE_SUBSCRIPTION_ID
$clientSecret = [string]$env:AZURE_CLIENT_SECRET
$pfx = [string]$env:WINDOWS_SIGNING_PFX

$azureReady = (Has $endpoint) -and (Has $account) -and (Has $profile)
$oidcReady = $azureReady -and (Has $client) -and (Has $tenant) -and (Has $subscription)
$secretReady = $azureReady -and (Has $client) -and (Has $tenant) -and (Has $clientSecret)

if ($isForkPr) {
    $mode = "skip"
} elseif ($oidcReady) {
    $mode = "azure-oidc"
} elseif ($secretReady) {
    $mode = "azure-secret"
} elseif (Has $pfx) {
    $mode = "pfx"
} else {
    $mode = "skip"
}

$signed = if ($mode -eq "skip") { "false" } else { "true" }

if ($mode -eq "skip") {
    Write-Host "Signing skipped (no Azure Artifact Signing or PFX credentials, or a fork PR)."
} else {
    Write-Host "Signing mode: $mode"
    Write-Host "Will sign:"
    Write-Host $fileList
}

function Write-GitHubOutput([string]$Name, [string]$Value) {
    if (-not $env:GITHUB_OUTPUT) { return }
    if ($Value -match "`n") {
        $delim = "EOF_$Name"
        Add-Content -Path $env:GITHUB_OUTPUT -Value "$Name<<$delim"
        Add-Content -Path $env:GITHUB_OUTPUT -Value $Value
        Add-Content -Path $env:GITHUB_OUTPUT -Value $delim
    } else {
        Add-Content -Path $env:GITHUB_OUTPUT -Value "$Name=$Value"
    }
}

Write-GitHubOutput mode $mode
Write-GitHubOutput signed $signed
Write-GitHubOutput files $fileList
Write-GitHubOutput nsis $nsisPath
Write-GitHubOutput stub $stubPath
Write-GitHubOutput app $appPath
