#!/bin/sh
# BusyBox udhcpc6 hook for HG680-KF. Keeps static link-local/ULA and SLAAC
# addresses; applies only the DHCPv6 IA_NA address/DNS supplied by the router.
LOG=/var/log/udhcpc6-events.log
RESOLV=/etc/resolv.conf
V6DNS=/etc/resolv.conf.v6dns
event="$1"
echo "$event: interface=${interface:-?} ipv6=${ipv6:-} ipv6prefix=${ipv6prefix:-} router=${router:-} dns=${dns:-}" >> "$LOG" 2>/dev/null

case "$event" in
deconfig)
    # Do not flush: this would remove the static ULA and SLAAC addresses too.
    exit 0
    ;;
bound|renew)
    if [ -n "$ipv6" ]; then
        ip -6 addr replace "$ipv6/128" dev "$interface" 2>>"$LOG" || \
            ip -6 addr add "$ipv6/128" dev "$interface" 2>>"$LOG"
    fi
    if [ -n "$router" ]; then
        for r in $router; do
            ip -6 route replace default via "$r" dev "$interface" 2>>"$LOG" || true
        done
    fi
    if [ -n "$dns" ]; then
        : > "$V6DNS"
        for d in $dns; do
            echo "nameserver $d" >> "$V6DNS"
        done
        chmod 644 "$V6DNS"
        touch "$RESOLV"
        for d in $dns; do
            grep -qE "^nameserver[[:space:]]+$d$" "$RESOLV" 2>/dev/null || echo "nameserver $d" >> "$RESOLV"
        done
    fi
    ;;
esac
exit 0
