#!/bin/sh
# Create a compact config/state/security backup under /data/backups, keep last 7.
set -u
DEST=/data/backups
mkdir -p "$DEST"
chmod 700 "$DEST"
STAMP=$(date -u +%Y%m%d-%H%M%S 2>/dev/null || date +%s)
OUT="$DEST/hg680-config-$STAMP.tar.gz"
LIST=/tmp/hg680-backup.list
: > "$LIST"
for p in /data/.hg680/ab-state /data/.hg680/current /data/.hg680/last_time /data/.hg680/panel.conf /data/.hg680/ota.key /data/.hg680/loader-last.log /etc/hg680-release /etc/nftables.nft /etc/doas.conf /etc/passwd /etc/group /etc/shadow /etc/dropbear /root/.ssh/authorized_keys /home/ops/.ssh/authorized_keys; do
    [ -e "$p" ] && echo "${p#/}" >> "$LIST"
done
if [ -s "$LIST" ]; then
    tar -C / -czf "$OUT" -T "$LIST" 2>/tmp/hg680-backup.err
    RC=$?
else
    RC=1
fi
rm -f "$LIST"
if [ $RC -ne 0 ]; then
    echo "ERROR backup failed rc=$RC: $(tr '\n' ' ' </tmp/hg680-backup.err)"
    exit $RC
fi
chmod 600 "$OUT"
echo "OK backup $OUT bytes=$(wc -c < "$OUT")"
# keep newest 7 archives
ls -1t "$DEST"/hg680-config-*.tar.gz 2>/dev/null | sed -n '8,$p' | while IFS= read -r old; do rm -f "$old"; echo "pruned $old"; done
