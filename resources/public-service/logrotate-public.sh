#!/bin/sh
# Ops-owned log rotation for /home/ops/public/logs (copytruncate style).
# Keeps current log and .1 backup; rotates at LOG_LIMIT bytes (default 1MiB).
BASE=/home/ops/public
LOGDIR="$BASE/logs"
LIMIT=${LOG_LIMIT:-1048576}
ONCE=${1:-}
mkdir -p "$LOGDIR"
chmod 700 "$LOGDIR" "$BASE" 2>/dev/null
rot() {
    f="$LOGDIR/$1"
    [ -f "$f" ] || return 0
    chmod 600 "$f" 2>/dev/null
    sz=$(wc -c < "$f" 2>/dev/null || echo 0)
    if [ "$sz" -gt "$LIMIT" ] 2>/dev/null; then
        cp "$f" "$f.1" 2>/dev/null
        chmod 600 "$f.1" 2>/dev/null
        : > "$f"
        chmod 600 "$f" 2>/dev/null
        echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null) rotated $1 size=$sz limit=$LIMIT"
    fi
}
if [ "$ONCE" = "--once" ]; then
    for n in public.log public6.log serveo.log dbclient.log cloudflared.log; do rot "$n"; done
    exit 0
fi
echo "logrotate-public started limit=$LIMIT interval=60s"
while true; do
    for n in public.log public6.log serveo.log dbclient.log cloudflared.log; do rot "$n"; done
    sleep 60
done
