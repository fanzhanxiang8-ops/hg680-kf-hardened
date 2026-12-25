#!/bin/sh
# HG680-KF headless IPv6 server: first real-rootfs bring-up init.
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

mount -t proc proc /proc 2>/dev/null
mount -t sysfs sysfs /sys 2>/dev/null
mount -t devtmpfs devtmpfs /dev 2>/dev/null
mkdir -p /dev/pts /dev/shm /run /var/run /var/log /tmp /root/.ssh /etc/dropbear /var/empty
mount -t devpts devpts /dev/pts 2>/dev/null
mount -t tmpfs tmpfs /run 2>/dev/null
mount -t tmpfs tmpfs /tmp 2>/dev/null
mount -t tmpfs tmpfs /dev/shm 2>/dev/null
chmod 1777 /tmp /dev/shm
chmod 700 /root /root/.ssh
chmod 600 /root/.ssh/authorized_keys 2>/dev/null

hostname hg680-kf 2>/dev/null || echo hg680-kf > /proc/sys/kernel/hostname
mount -t proc proc /proc 2>/dev/null || true

# Loopback and wired GMAC. The hix5hd2 driver registers eth0 with a random MAC
# because the minimal DTS intentionally carries no MAC; program factory MAC.
ip link set lo up
ip link set eth0 address __MAC__
ip link set eth0 up
sleep 1
ip -4 addr add 169.254.124.222/16 dev eth0 2>/dev/null
ip -6 addr add fd00:680::2/64 dev eth0 nodad 2>/dev/null
# Persistent data filesystem: p22 in final A/B layout, legacy p19 fallback.
mkdir -p /data
for data_dev in /dev/mmcblk0p22 /dev/mmcblk0p19; do
    if [ -b "$data_dev" ] && mount -t ext4 "$data_dev" /data 2>/dev/null; then
        break
    fi
done
# Restore last saved wall clock immediately (no RTC); NTP will correct it later.
if [ -f /data/.hg680/last_time ]; then
    date -s @"$(cat /data/.hg680/last_time 2>/dev/null)" >/dev/null 2>&1 || true
fi
# Keep IPv6 host (not router); accept router advertisements when upstream offers them.
echo 0 > /proc/sys/net/ipv6/conf/eth0/forwarding 2>/dev/null
echo 1 > /proc/sys/net/ipv6/conf/eth0/accept_ra 2>/dev/null

# DHCPv4 for router LAN: gets IP/default route/DNS while keeping our static
# link-local IPv4 + ULA IPv6 fallbacks. Without a DHCP server (PC direct link)
# udhcpc stays in background with -b and does not disturb the static addresses.
# DHCPv4 + DHCPv6 IA_NA/DNS. Wait in background for PHY carrier and the
# kernel link-local IPv6 address before starting clients, so boot on a router
# succeeds on the first discover; never block hg680-health/SSH here.
(
    i=0
    while [ $i -lt 20 ]; do
        [ "$(cat /sys/class/net/eth0/carrier 2>/dev/null)" = "1" ] && break
        sleep 1
        i=$((i + 1))
    done
    i=0
    while [ $i -lt 20 ]; do
        ip -6 addr show dev eth0 scope link 2>/dev/null | grep -q 'inet6 fe80:' && break
        sleep 1
        i=$((i + 1))
    done
    echo "carrier=$(cat /sys/class/net/eth0/carrier 2>/dev/null) linklocal_ready=$(ip -6 addr show dev eth0 scope link 2>/dev/null | grep -c 'inet6 fe80:')"
    UDHCPC_SCRIPT=/usr/local/bin/hg680-udhcpc-hook.sh
    [ -x "$UDHCPC_SCRIPT" ] || UDHCPC_SCRIPT=/usr/share/udhcpc/default.script
    if [ -x /sbin/udhcpc ] && [ -x "$UDHCPC_SCRIPT" ]; then
        /sbin/udhcpc -i eth0 -b -t 5 -T 2 -x hostname:hg680-kf -s "$UDHCPC_SCRIPT" -p /run/udhcpc.eth0.pid >>/var/log/udhcpc.log 2>&1 &
        echo $! > /run/udhcpc.pid
    fi
    UDHCPC6_SCRIPT=/usr/local/bin/hg680-udhcpc6-hook.sh
    if [ -x /sbin/udhcpc6 ] && [ -x "$UDHCPC6_SCRIPT" ]; then
        /sbin/udhcpc6 -i eth0 -b -t 5 -T 2 -s "$UDHCPC6_SCRIPT" -p /run/udhcpc6.eth0.pid >>/var/log/udhcpc6.log 2>&1 &
        echo $! > /run/udhcpc6.pid
    fi
) >/var/log/net-dhcp-launcher.log 2>&1 &

# NTP: wait for DHCP route + resolv.conf, then step clock once and run ntpd
# continuously; persist clock every 11 min / on step for next boot.
(
    i=0
    while [ $i -lt 40 ]; do
        ip route show default 2>/dev/null | grep -q '^default' && grep -q '^nameserver' /etc/resolv.conf 2>/dev/null && break
        sleep 1
        i=$((i + 1))
    done
    echo "ntp launcher: route=$(ip route show default 2>/dev/null | head -1) resolv=$(tr '\n' ' ' < /etc/resolv.conf 2>/dev/null)"
    ntpd -n -q -p ntp.aliyun.com -p cn.pool.ntp.org 2>&1
    /usr/local/bin/hg680-saveclock.sh
    exec ntpd -n -p ntp.aliyun.com -p cn.pool.ntp.org -S /usr/local/bin/hg680-saveclock.sh 2>&1
) >>/var/log/ntpd.log 2>&1 &

# Host firewall: nftables default-drop inbound. If kernel lacks nf_tables or
# the ruleset is missing, log the exact error and continue boot (SSH stays up).
if [ -x /usr/sbin/nft ] && [ -f /etc/nftables.nft ]; then
    if /usr/sbin/nft -f /etc/nftables.nft >/var/log/nftables-load.log 2>&1; then
        echo "OK nftables: loaded /etc/nftables.nft" >>/var/log/nftables-load.log
    else
        echo "ERROR nftables: failed to load /etc/nftables.nft (kernel Netfilter missing or rule error); continuing without host firewall" >>/var/log/nftables-load.log
    fi
fi

# Service supervision. Rust supervisor owns hg680-health (first), hg680d,
# hg680-panel and foreground Dropbear; it respawns crashed services and
# implements graceful shutdown. If the supervisor binary is missing we keep
# the old direct-start path so the box always comes up.
if [ -x /usr/local/bin/hg680-supervisor ]; then
    /usr/local/bin/hg680-supervisor >>/var/log/hg680-supervisor.log 2>&1 &
    echo $! > /run/hg680-supervisor.pid
else
    echo "WARN supervisor: /usr/local/bin/hg680-supervisor missing; using direct service start" >/var/log/hg680-supervisor.log
    if [ -x /usr/local/bin/hg680d ]; then
        /usr/local/bin/hg680d --deviceinfo /dev/mmcblk0p5 --iface eth0 --bind '[fd00:680::2]:8080' --interval 15 >/var/log/hg680d.log 2>&1 &
        echo $! > /run/hg680d.pid
    fi
    if [ -x /usr/local/bin/hg680-health ]; then
        /usr/local/bin/hg680-health --state /data/.hg680/ab-state --current /data/.hg680/current --watchdog /dev/watchdog --interval 2 --commit-after 35 --fail-grace 45 >/var/log/hg680-health-console.log 2>&1 &
        echo $! > /run/hg680-health.pid
    fi
    if [ -x /usr/local/bin/hg680-panel ] && [ -f /data/.hg680/panel.conf ]; then
        /usr/local/bin/hg680-panel --config /data/.hg680/panel.conf --bind 127.0.0.1:8080 >>/var/log/hg680-panel.log 2>&1 &
        echo $! > /run/hg680-panel.pid
    fi
    dropbear -R -s -T 3 -w -p [::]:22 -p 0.0.0.0:22 -P /run/dropbear.pid
fi

echo ""
echo "=== HG680-KF headless rootfs booted ==="
uname -a
ip -br link show eth0
ip -6 addr show dev eth0
ip -4 addr show dev eth0
echo "--- listening TCP sockets ---"
netstat -lnt 2>/dev/null || ss -lnt 2>/dev/null || cat /proc/net/tcp6 | head -5
echo "=== serial shell ready (login not required on ttyAMA0) ==="
exec /bin/sh -i
