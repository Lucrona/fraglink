#!/usr/bin/env bash
# Publish a CI build to the auto-updater: copies the signed NSIS installer, its .sig and
# latest.json from a GitHub Actions run to the server's /var/www/fraglink-updates (Caddy serves it
# at https://playfraglink.com/updates/ and http://119.42.54.86/updates/). Installed clients check
# latest.json at startup and every hour. The previous manifest is kept as latest.json.prev.
# A copy of the NSIS installer is also published as fraglink-setup.exe for the website
# Download button (https://playfraglink.com/download/fraglink-setup.exe).
#
#   scripts/publish-update.sh <run-id>              # the CI run of the release tag
#   scripts/publish-update.sh <run-id> --with-stub  # also publish FraglinkSetup.exe
#
# --with-stub is only for when the stub itself has changed. Do not upload a new
# stub on every app release: its signed SmartScreen reputation depends on the
# file staying the same. The website Download button is not pointed at the stub
# until Lucrona says so.
#
# Needs gh (GH_CONFIG_DIR as usual), unzip, ssh/scp. Env: FRAGLINK_HOST, FRAGLINK_SSH_USER, FRAGLINK_SSH_KEY.
set -euo pipefail
RUN=${1:?usage: publish-update.sh <run-id> [--with-stub]}
WITH_STUB=0
if [ "${2:-}" = "--with-stub" ]; then WITH_STUB=1; fi
HOST=${FRAGLINK_HOST:-119.42.54.86}
USER_=${FRAGLINK_SSH_USER:-fraglink}
KEY=${FRAGLINK_SSH_KEY:-$HOME/.ssh/fraglink_binarylane}
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
ID=$(gh api "repos/Lucrona/fraglink/actions/runs/$RUN/artifacts" --jq '.artifacts[] | select(.name|startswith("fraglink-windows-installers")) | .id')
gh api "repos/Lucrona/fraglink/actions/artifacts/$ID/zip" > "$TMP/a.zip"
unzip -q "$TMP/a.zip" -d "$TMP"
EXE=$(ls "$TMP"/nsis/*-setup.exe)
test -f "$EXE.sig" && test -f "$TMP/nsis/latest.json"
# setup.json is for FraglinkSetup.exe (the website stub). It is not used until
# that stub is the public download; publishing the file now is safe.
SETUP_JSON="$TMP/nsis/setup.json"
scp -i "$KEY" "$EXE" "$EXE.sig" "$USER_@$HOST:/var/www/fraglink-updates/"
if [ -f "$SETUP_JSON" ]; then
  scp -i "$KEY" "$SETUP_JSON" "$USER_@$HOST:/var/www/fraglink-updates/setup.json.new"
  ssh -i "$KEY" "$USER_@$HOST" 'cd /var/www/fraglink-updates && mv -f setup.json.new setup.json'
fi
# Website Download uses this short name. latest.json still points at the
# versioned file, so signatures and already-installed apps are unchanged.
BASE=$(basename "$EXE")
ssh -i "$KEY" "$USER_@$HOST" "cd /var/www/fraglink-updates && cp -f '$BASE' fraglink-setup.exe.new && mv -f fraglink-setup.exe.new fraglink-setup.exe"
# latest.json last, so clients never see a manifest before its installer is there
scp -i "$KEY" "$TMP/nsis/latest.json" "$USER_@$HOST:/var/www/fraglink-updates/latest.json.new"
ssh -i "$KEY" "$USER_@$HOST" 'cd /var/www/fraglink-updates && cp latest.json latest.json.prev && mv latest.json.new latest.json'
curl -fsS "https://playfraglink.com/updates/latest.json"

if [ "$WITH_STUB" = "1" ]; then
  STUB=$(ls "$TMP"/../FraglinkSetup.exe "$TMP"/FraglinkSetup.exe target/release/FraglinkSetup.exe 2>/dev/null | head -n1 || true)
  # The CI artifact zip may have the stub at the root next to nsis/
  STUB=${STUB:-$(find "$TMP" -maxdepth 2 -name 'FraglinkSetup.exe' | head -n1)}
  test -n "$STUB" && test -f "$STUB"
  scp -i "$KEY" "$STUB" "$USER_@$HOST:/var/www/fraglink-updates/FraglinkSetup.exe.new"
  ssh -i "$KEY" "$USER_@$HOST" 'cd /var/www/fraglink-updates && mv -f FraglinkSetup.exe.new FraglinkSetup.exe'
  echo "published FraglinkSetup.exe (the website stub)"
fi
