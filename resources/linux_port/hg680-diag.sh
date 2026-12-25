#!/bin/sh
# hg680-diag: one-shot readable health/state diagnostics for HG680-KF A/B.
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
# Non-root ops users transparently use the whitelisted doas entry; root runs directly.
if [ "$(id -u 2>/dev/null)" != "0" ] && command -v doas >/dev/null 2>&1; then
    exec doas /usr/local/bin/hg680-diag "$@"
fi
STATE=${STATE:-/data/.hg680/ab-state}
CURRENT=${CURRENT:-/data/.hg680/current}
echo "================ HG680-KF DIAGNOSTICS ================"
echo "[SYS] uptime: $(uptime 2>/dev/null || echo '?')"
echo "[TIME] utc=$(date -u '+%Y-%m-%d %H:%M:%S UTC' 2>/dev/null || echo '?') ntp=$(ps 2>/dev/null | grep -q '[n]tpd' && echo RUNNING || echo NOT_RUNNING)"
echo "[BOOT] kernel: $(uname -a)"
echo "[BOOT] cmdline: $(cat /proc/cmdline 2>/dev/null)"
ROOT=$(grep -o 'root=[^ ]*' /proc/cmdline 2>/dev/null | head -1)
echo "[BOOT] running root: ${ROOT:-unknown}"
echo "[AB] Loader boot marker (how this boot started): $(tr '\n' ' ' < "$CURRENT" 2>/dev/null || echo MISSING)"
echo "[AB] state ($STATE):"
if [ -x /usr/local/bin/hg680-ab ] && [ -f "$STATE" ]; then
    /usr/local/bin/hg680-ab --state "$STATE" status 2>&1 | sed 's/^/       /'
else
    echo "       ERROR: hg680-ab missing or state file absent"
fi
echo "[WATCHDOG] /sys/class/watchdog/watchdog0: state=$(cat /sys/class/watchdog/watchdog0/state 2>/dev/null || echo ABSENT) timeout=$(cat /sys/class/watchdog/watchdog0/timeout 2>/dev/null || echo '?')s nowayout=$(cat /sys/class/watchdog/watchdog0/nowayout 2>/dev/null || echo '?') identity=$(cat /sys/class/watchdog/watchdog0/identity 2>/dev/null || echo '?')"
HPID=$(cat /run/hg680-health.pid 2>/dev/null)
if [ -n "$HPID" ] && kill -0 "$HPID" 2>/dev/null; then
    echo "[HEALTH] process: RUNNING pid=$HPID $(tr '\0' ' ' < /proc/$HPID/cmdline 2>/dev/null | cut -c1-150)"
else
    echo "[HEALTH] process: NOT RUNNING (pidfile=/run/hg680-health.pid pid=${HPID:-none})"
fi
echo "[HEALTH] recent log (/var/log/hg680-health.log):"
tail -12 /var/log/hg680-health.log 2>/dev/null | sed 's/^/       /' || echo "       (no log)"
DPID=$(cat /run/hg680d.pid 2>/dev/null)
if [ -n "$DPID" ] && kill -0 "$DPID" 2>/dev/null; then echo "[SERVICES] hg680d: RUNNING pid=$DPID"; else echo "[SERVICES] hg680d: NOT RUNNING (pidfile=/run/hg680d.pid pid=${DPID:-none})"; fi
BPID=$(cat /run/dropbear.pid 2>/dev/null)
if [ -n "$BPID" ] && kill -0 "$BPID" 2>/dev/null; then echo "[SERVICES] dropbear: RUNNING pid=$BPID"; else echo "[SERVICES] dropbear: NOT RUNNING (pidfile=/run/dropbear.pid pid=${BPID:-none})"; fi
PANELPID=$(cat /run/hg680-panel.pid 2>/dev/null)
if [ -n "$PANELPID" ] && kill -0 "$PANELPID" 2>/dev/null; then
    echo "[PANEL] hg680-panel RUNNING pid=$PANELPID rss=$(awk '/VmRSS/{print $2}' /proc/$PANELPID/status 2>/dev/null)KiB bind=127.0.0.1:8080 (reach via SSH -L 8080:127.0.0.1:8080; no direct LAN HTTP)"
else
    echo "[PANEL] WARNING: hg680-panel NOT running (pidfile /run/hg680-panel.pid)"
fi
SUPPID=$(cat /run/hg680-supervisor.pid 2>/dev/null)
if [ -n "$SUPPID" ] && kill -0 "$SUPPID" 2>/dev/null; then
    echo "[SUPERVISOR] hg680-supervisor RUNNING pid=$SUPPID rss=$(awk '/VmRSS/{print $2}' /proc/$SUPPID/status 2>/dev/null)KiB (respawn health/hg680d/panel/dropbear; graceful shutdown)"
else
    echo "[SUPERVISOR] WARNING: hg680-supervisor NOT running (fallback direct services or fault)"
fi
echo "[NET] $(ip -br addr show eth0 2>/dev/null || echo 'eth0 info unavailable')"
echo "[NET] carrier=$(cat /sys/class/net/eth0/carrier 2>/dev/null || echo '?') operstate=$(cat /sys/class/net/eth0/operstate 2>/dev/null || echo '?')"
echo "[PORTS] $(netstat -lnt 2>/dev/null | grep -E ':(22|8080) ' | tr '\n' ';' || true)"
if [ -x /usr/sbin/nft ]; then
    if /usr/sbin/nft list table inet hg680 2>/dev/null | grep -q 'policy drop'; then
        echo "[FIREWALL] nftables table inet hg680 loaded, input policy=drop"
    else
        echo "[FIREWALL] WARNING: nftables table inet hg680 NOT loaded (host firewall inactive)"
    fi
else
    echo "[FIREWALL] ERROR: /usr/sbin/nft missing"
fi
if [ -r /sys/class/thermal/thermal_zone0/temp ]; then
    TEMP_MC=$(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null)
    TEMP_C=$((TEMP_MC / 1000))
    PASS_MC=$(cat /sys/class/thermal/thermal_zone0/trip_point_0_temp 2>/dev/null || echo '?')
    HOT_MC=$(cat /sys/class/thermal/thermal_zone0/trip_point_1_temp 2>/dev/null || echo '?')
    CRIT_MC=$(cat /sys/class/thermal/thermal_zone0/trip_point_2_temp 2>/dev/null || echo '?')
    echo "[THERMAL] zone0 soc-thermal=${TEMP_C}C (raw=${TEMP_MC}mC) trips: passive=${PASS_MC}mC hot=${HOT_MC}mC critical=${CRIT_MC}mC"
else
    echo "[THERMAL] ERROR: /sys/class/thermal/thermal_zone0 absent (thermal driver/DTB not active)"
fi
if [ -x /usr/sbin/nft ] && ! /usr/sbin/nft list table inet hg680 2>/dev/null | grep -q 'policy drop'; then echo "       ERROR: nftables firewall table inet hg680 not active"; PROBLEMS=$((PROBLEMS+1)); fi
echo "[MEM] $(free -k 2>/dev/null | awk '/^Mem:/{print "total="$2"KiB used="$3"KiB free="$4"KiB available="$7"KiB"}')"
echo "[MEM] health_rss=$(awk '/VmRSS/{print $2"KiB"}' /proc/$(cat /run/hg680-health.pid 2>/dev/null)/status 2>/dev/null || echo '?') hg680d_rss=$(awk '/VmRSS/{print $2"KiB"}' /proc/$(cat /run/hg680d.pid 2>/dev/null)/status 2>/dev/null || echo '?')"
echo "[LOADER] last persisted Loader log (/data/.hg680/loader-last.log):"
tail -20 /data/.hg680/loader-last.log 2>/dev/null | sed 's/^/       /' || echo "       (none)"
echo "[VERDICT]"
PROBLEMS=0
for w in /dev/watchdog; do [ -e "$w" ] || { echo "       ERROR: watchdog device missing"; PROBLEMS=$((PROBLEMS+1)); }; done
WDSTATE=$(cat /sys/class/watchdog/watchdog0/state 2>/dev/null)
[ "$WDSTATE" = active ] || { echo "       ERROR: watchdog NOT active (state=$WDSTATE)"; PROBLEMS=$((PROBLEMS+1)); }
HPID=$(cat /run/hg680-health.pid 2>/dev/null)
{ [ -n "$HPID" ] && kill -0 "$HPID" 2>/dev/null; } || { echo "       ERROR: hg680-health not running -> no watchdog feeder (pidfile /run/hg680-health.pid)"; PROBLEMS=$((PROBLEMS+1)); }
DPID=$(cat /run/hg680d.pid 2>/dev/null)
{ [ -n "$DPID" ] && kill -0 "$DPID" 2>/dev/null; } || { echo "       ERROR: hg680d not running -> port 8080 health check will fail (pidfile /run/hg680d.pid)"; PROBLEMS=$((PROBLEMS+1)); }
BPID=$(cat /run/dropbear.pid 2>/dev/null)
{ [ -n "$BPID" ] && kill -0 "$BPID" 2>/dev/null; } || { echo "       ERROR: dropbear not running -> SSH/port22 health check will fail (pidfile /run/dropbear.pid)"; PROBLEMS=$((PROBLEMS+1)); }
PANELPID=$(cat /run/hg680-panel.pid 2>/dev/null)
{ [ -n "$PANELPID" ] && kill -0 "$PANELPID" 2>/dev/null; } || { echo "       ERROR: hg680-panel not running -> management panel unavailable"; PROBLEMS=$((PROBLEMS+1)); }
SUPPID=$(cat /run/hg680-supervisor.pid 2>/dev/null)
{ [ -n "$SUPPID" ] && kill -0 "$SUPPID" 2>/dev/null; } || { echo "       ERROR: hg680-supervisor not running -> no service respawn/graceful shutdown"; PROBLEMS=$((PROBLEMS+1)); }
[ "$(cat /sys/class/net/eth0/carrier 2>/dev/null)" = 1 ] || { echo "       ERROR: eth0 carrier not up"; PROBLEMS=$((PROBLEMS+1)); }
if [ -r /sys/class/thermal/thermal_zone0/temp ]; then
    CUR_MC=$(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null)
    LIM_MC=$(cat /sys/class/thermal/thermal_zone0/trip_point_2_temp 2>/dev/null)
    if [ -n "$CUR_MC" ] && [ -n "$LIM_MC" ] && [ "$CUR_MC" -ge "$LIM_MC" ] 2>/dev/null; then echo "       ERROR: SoC temperature ${CUR_MC}mC >= critical ${LIM_MC}mC"; PROBLEMS=$((PROBLEMS+1)); fi
else
    echo "       ERROR: thermal zone missing -> no temperature/over-temp protection telemetry"; PROBLEMS=$((PROBLEMS+1))
fi
if [ -f "$STATE" ]; then
    ACTIVE=$(sed -n 's/^active=//p' "$STATE"); TRIAL=$(sed -n 's/^trial=//p' "$STATE")
    MARK_TRIAL=$(sed -n 's/^trial=//p' "$CURRENT" 2>/dev/null)
    if [ -n "$TRIAL" ]; then echo "       INFO: trial pending for slot=$TRIAL (Loader tries=$(sed -n 's/^tries=//p' "$STATE")); health should commit after 35s if healthy"; fi
    if [ -z "$TRIAL" ] && [ "$MARK_TRIAL" = "1" ]; then echo "       INFO: this boot started as a trial and health has already COMMITTED it; marker trial=1 is only the boot-start record"; fi
    nodev=""; [ "$ACTIVE" = a ] && nodev=p18; [ "$ACTIVE" = b ] && nodev=p21
    if [ -n "$ROOT" ] && [ -n "$nodev" ]; then case "$ROOT" in *mmcblk0p18|*p18) r=a;; *mmcblk0p21|*p21) r=b;; *) r=other;; esac; [ "$r" = "$ACTIVE" ] || { echo "       WARNING: running root ($ROOT) differs from state active=$ACTIVE"; }; fi
fi
[ $PROBLEMS -eq 0 ] && echo "       OK: no local problem detected" || echo "       FAIL: $PROBLEMS problem(s) listed above"
exit $PROBLEMS
