#!/bin/sh
# Nightly pg_dump of the fraglink database. Everything in the backup folder (nightly
# dumps and the manual pre-* dumps/folders, *.www.tgz site copies and announcements CSVs
# taken before deploys) is deleted once it is 14 days old.
#
# The folder stays closed (0700 postgres). The web server reads only the summary written
# after each successful run, outside the folder, to report on backups in Admin.
set -eu
umask 077
DIR=/var/backups/fraglink
STATE=/var/lib/fraglink-backup
install -d -m 700 -o postgres -g postgres "$DIR"
F="$DIR/fraglink-$(date +%Y%m%d-%H%M%S).dump"
runuser -u postgres -- pg_dump -Fc -d fraglink -f "$F.part"
chmod 0600 "$F.part"
mv "$F.part" "$F"
find "$DIR" -mindepth 1 -maxdepth 1 -mtime +13 \
  \( -name 'fraglink-*.dump' -o -name 'pre-*' -o -name '*.www.tgz' -o -name 'announcements-*.csv' \) \
  -exec rm -rf -- {} +

# Summary: how many dumps there are and the newest one. Written to a temporary file in
# the same folder and renamed, so a reader never sees half of it.
install -d -m 755 -o root -g root "$STATE"
COUNT=$(find "$DIR" -mindepth 1 -maxdepth 1 -type f -name 'fraglink-*.dump' | wc -l)
NAME=$(find "$DIR" -mindepth 1 -maxdepth 1 -type f -name 'fraglink-*.dump' -printf '%T@ %f\n' |
  sort -rn | head -n 1 | cut -d ' ' -f 2- | tr -cd 'A-Za-z0-9._-')
MODIFIED=$(date -u -r "$DIR/$NAME" +%Y-%m-%dT%H:%M:%SZ)
BYTES=$(stat -c %s "$DIR/$NAME")
TMP=$(mktemp "$STATE/.status.XXXXXX")
printf '{"count":%d,"newest":{"name":"%s","modified":"%s","bytes":%d},"written_at":"%s"}\n' \
  "$COUNT" "$NAME" "$MODIFIED" "$BYTES" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$TMP"
chmod 0644 "$TMP"
mv -f "$TMP" "$STATE/status.json"
