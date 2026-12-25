#!/bin/sh
# Preserve static link-local IPv4 fallback on deconfig; delegate DHCP events
# (bound/renew) to Alpine's default udhcpc script which sets address, routes,
# and /etc/resolv.conf from DHCP lease.
if [ "$1" = "deconfig" ]; then
    exit 0
fi
/usr/share/udhcpc/default.script "$@"
RC=$?
# Keep DHCPv6 DNS servers in resolv.conf when DHCPv4 rewrites it.
if [ -s /etc/resolv.conf.v6dns ]; then
    for ns in $(awk '/^nameserver/{print $2}' /etc/resolv.conf.v6dns 2>/dev/null); do
        grep -qE "^nameserver[[:space:]]+$ns$" /etc/resolv.conf 2>/dev/null || echo "nameserver $ns" >> /etc/resolv.conf
    done
fi
exit $RC
