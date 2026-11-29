# PFX fallback for Fraglink Windows Authenticode signing.
# CI prefers Azure Artifact Signing and only runs this script when
# WINDOWS_SIGNING_PFX is set and Azure credentials are not. Still skips
# cleanly when WINDOWS_SIGNING_PFX is empty, so a local run is safe.
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Files
)

$ErrorActionPreference = "Stop"
$pfxB64 = [string]$env:WINDOWS_SIGNING_PFX
if ([string]::IsNullOrWhiteSpace($pfxB64)) {
    Write-Host "No WINDOWS_SIGNING_PFX secret; skipping Authenticode signing."
    exit 0
}
if (-not $Files -or $Files.Count -eq 0) {
    throw "sign-windows.ps1: pass one or more .exe paths"
}

$ts = $env:WINDOWS_SIGNING_TIMESTAMP_URL
if ([string]::IsNullOrWhiteSpace($ts)) { $ts = "http://time.certum.pl" }

$work = Join-Path $env:RUNNER_TEMP "fraglink-sign"
if (-not $work) { $work = Join-Path $env:TEMP "fraglink-sign" }
New-Item -ItemType Directory -Force -Path $work | Out-Null
$pfxPath = Join-Path $work "codesign.pfx"
[IO.File]::WriteAllBytes($pfxPath, [Convert]::FromBase64String($pfxB64.Trim()))

$signtool = $null
$kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
if (Test-Path $kits) {
    $signtool = Get-ChildItem -Path $kits -Recurse -Filter signtool.exe |
        Where-Object { $_.FullName -match "\\x64\\signtool.exe$" } |
        Sort-Object FullName -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $signtool) {
    $signtool = "signtool"
}

$password = [string]$env:WINDOWS_SIGNING_PFX_PASSWORD
foreach ($file in $Files) {
    if (-not (Test-Path $file)) { throw "missing file to sign: $file" }
    Write-Host "Signing $file"
    & $signtool sign /fd SHA256 /td SHA256 /tr $ts /f $pfxPath /p $password /d "Fraglink" $file
    if ($LASTEXITCODE -ne 0) { throw "signtool failed on $file (exit $LASTEXITCODE)" }
    & $signtool verify /pa $file
    if ($LASTEXITCODE -ne 0) { throw "signature verify failed on $file" }
}

Remove-Item $pfxPath -Force -ErrorAction SilentlyContinue
Write-Host "Signed $($Files.Count) file(s)."
