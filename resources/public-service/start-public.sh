#!/bin/sh
# Start the non-root public demo: loopback Rust site + Serveo HTTPS tunnel +
# direct IPv6 Rust site on [::]:8082 (nft live rule re-applied via doas nft).
BASE=/home/ops/public
cd "$BASE" || exit 1
[ -f public.pid ] && kill "$(cat public.pid)" 2>/dev/null
[ -f public6.pid ] && kill "$(cat public6.pid)" 2>/dev/null
[ -f serveo.pid ] && kill "$(cat serveo.pid)" 2>/dev/null
sleep 1
busybox nohup ./bin/hg680-public --bind 127.0.0.1:8081 >logs/public.log 2>&1 &
echo $! > public.pid
sleep 1
busybox nohup ./bin/hg680-public --bind '[::]:8082' >logs/public6.log 2>&1 &
echo $! > public6.pid
sleep 1
busybox nohup ./dbclient-root/usr/bin/dbclient -y -T -i tunnel_key -R 80:127.0.0.1:8081 serveo.net >logs/serveo.log 2>&1 &
echo $! > serveo.pid
sleep 1
# Open only the direct IPv6 demo port (8082, global unicast only, rate-limited).
doas /usr/sbin/nft list chain inet hg680 input 2>/dev/null | grep -q 'tcp dport 8082' || doas /usr/sbin/nft add rule inet hg680 input ip6 saddr 2000::/3 tcp dport 8082 ct state new limit rate 60/minute burst 20 packets accept
# Start ops-owned log rotation watcher if not already running.
if [ ! -f logrotate.pid ] || ! kill -0 "$(cat logrotate.pid)" 2>/dev/null; then
    busybox nohup ./logrotate-public.sh >logs/logrotate.log 2>&1 &
    echo $! > logrotate.pid
fi
sleep 8
echo "public pid=$(cat public.pid) public6 pid=$(cat public6.pid) tunnel pid=$(cat serveo.pid)"
sed -e 's/\x1b\[[0-9;]*m//g' logs/serveo.log 2>/dev/null | grep -Eo 'https://[a-zA-Z0-9._-]+' | head -1 || true
