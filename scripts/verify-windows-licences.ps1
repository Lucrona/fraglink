# Check that the built NSIS installer, MSI and portable exe carry the licence and
# notice files, byte for byte. Run from the repository root after `tauri build`.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# Installed path -> source file in the repository.
$files = [ordered]@{
  'LICENSE.txt'                   = 'LICENSE'
  'THIRD-PARTY-NOTICES.txt'       = 'THIRD-PARTY-NOTICES.txt'
  'fonts/RussoOne-OFL.txt'        = 'apps/desktop/ui/fonts/RussoOne-OFL.txt'
  'fonts/LICENSE-wine-tahoma.txt' = 'apps/desktop/ui/fonts/LICENSE-wine-tahoma.txt'
}

function Write-FileListing([string]$root, [string]$label) {
  Write-Host "${label}: files found under ${root}:"
  if (-not (Test-Path -LiteralPath $root)) { Write-Host '  (folder does not exist)'; return }
  Get-ChildItem -LiteralPath $root -Recurse -File -Force | Sort-Object FullName | ForEach-Object {
    Write-Host "  $([IO.Path]::GetRelativePath($root, $_.FullName)) ($($_.Length) bytes)"
  }
}

# $unpacked is the whole extracted tree, listed when something is wrong.
function Test-LicenceFiles([string]$root, [string]$label, [string]$unpacked) {
  foreach ($entry in $files.GetEnumerator()) {
    $path = Join-Path $root $entry.Key
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
      Write-FileListing $unpacked $label
      throw "${label}: missing $($entry.Key)"
    }
    if ((Get-FileHash -LiteralPath $path).Hash -ne (Get-FileHash -LiteralPath $entry.Value).Hash) {
      Write-FileListing $unpacked $label
      throw "${label}: $($entry.Key) differs from $($entry.Value)"
    }
  }
  Write-Host "${label}: licence files present and identical"
}

# The folder holding fraglink.exe inside an unpacked installer.
function Find-AppFolder([string]$root, [string]$label) {
  $exe = @(Get-ChildItem -LiteralPath $root -Recurse -File -Filter 'fraglink.exe')
  if ($exe.Count -ne 1) {
    Write-FileListing $root $label
    throw "${label}: expected one fraglink.exe, found $($exe.Count)"
  }
  return $exe[0].DirectoryName
}

function Get-Single([string]$pattern) {
  $found = @(Get-ChildItem -Path $pattern -File)
  if ($found.Count -ne 1) { throw "expected one file matching $pattern, found $($found.Count)" }
  return $found[0].FullName
}

$work = Join-Path ([IO.Path]::GetTempPath()) "fraglink-licences-$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $work | Out-Null

$setup = Get-Single 'target/release/bundle/nsis/*-setup.exe'
$sevenZip = (Get-Command 7z -ErrorAction SilentlyContinue)
$sevenZip = if ($sevenZip) { $sevenZip.Source } else { Join-Path $env:ProgramFiles '7-Zip\7z.exe' }
& $sevenZip x -y "-o$work\nsis" $setup | Out-Null
if ($LASTEXITCODE -ne 0) { throw "7-Zip could not unpack the NSIS installer ($LASTEXITCODE)" }
Test-LicenceFiles (Find-AppFolder "$work\nsis" 'NSIS installer') 'NSIS installer' "$work\nsis"

$msi = Get-Single 'target/release/bundle/msi/*.msi'
$msiRun = Start-Process msiexec.exe -Wait -PassThru -ArgumentList "/a `"$msi`" /qn TARGETDIR=`"$work\msi`""
if ($msiRun.ExitCode -ne 0) { throw "msiexec could not unpack the MSI ($($msiRun.ExitCode))" }
Test-LicenceFiles (Find-AppFolder "$work\msi" 'MSI installer') 'MSI installer' "$work\msi"

# The portable download is this exe on its own, so copy it away from the build
# folder and ask it for the files it carries. It is a GUI program: wait for it.
$portable = Join-Path $work 'portable'
New-Item -ItemType Directory -Path $portable | Out-Null
Copy-Item -LiteralPath 'target/release/fraglink.exe' -Destination $portable
$run = Start-Process (Join-Path $portable 'fraglink.exe') -PassThru -ArgumentList "--export-licences `"$portable\out`""
$null = $run.Handle  # without this, ExitCode can come back empty
if (-not $run.WaitForExit(60000)) {
  $run.Kill()
  throw 'portable exe did not exit after --export-licences'
}
if ($run.ExitCode -ne 0) { throw "portable exe could not export its licence files ($($run.ExitCode))" }
Test-LicenceFiles "$portable\out" 'Portable exe' "$portable\out"

Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
