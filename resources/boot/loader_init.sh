#!/bin/sh
# Read-only HG680-KF first-stage Loader with structured diagnostics.
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
STATE_DIR=/data/.hg680
STATE=$STATE_DIR/ab-state
AB=/usr/local/bin/hg680-ab
LOG_FILE=
BLKDEVPARTS='blkdevparts=mmcblk0:2M(fastboot),512K(bootargs),512K(bootargsbak),19M(recovery),2M(deviceinfo),8M(securestore),2M(atf),8M(baseparam),8M(pqparam),2M(dtbo),10M(logo),10M(logobak),20M(dfx),20M(recoverybak),60M(boot),20M(misc),20M(trustedcore),1200M(rootfsA),64M(kernelB),128M(loader),1024M(rootfsB),-(data)'

log() {
    if [ -n "$LOG_FILE" ]; then
        echo "[LOADER] $*" | tee -a "$LOG_FILE"
    else
        echo "[LOADER] $*"
    fi
}
rawlog() {
    if [ -n "$LOG_FILE" ]; then echo "$*" | tee -a "$LOG_FILE"; else echo "$*"; fi
}

log "STEP init: mounting proc/sys/devtmpfs, host=$(uname -r)"
mount -t proc proc /proc 2>/dev/null
mount -t sysfs sysfs /sys 2>/dev/null
mount -t devtmpfs devtmpfs /dev 2>/dev/null
mkdir -p /dev/pts /dev/shm /run /tmp /data /root/.ssh /etc/dropbear /var/empty /var/log
mount -t devpts devpts /dev/pts 2>/dev/null
mount -t tmpfs tmpfs /run 2>/dev/null
mount -t tmpfs tmpfs /tmp 2>/dev/null
chmod 700 /root /root/.ssh 2>/dev/null
chmod 600 /root/.ssh/authorized_keys 2>/dev/null
hostname hg680-loader 2>/dev/null

# Independent rescue network + SSH (available whenever we stay in Loader).
log "STEP rescue-net: bringing up eth0 and Dropbear"
ip link set lo up
MAC=
i=0
while [ $i -lt 50 ]; do
    MAC=$(dd if=/dev/mmcblk0p5 bs=17 count=1 2>/dev/null)
    [ -n "$MAC" ] && break
    i=$((i + 1))
    sleep 0.1 2>/dev/null || usleep 100000 2>/dev/null || sleep 1
done
if [ -n "$MAC" ]; then
    log "OK rescue-net: factory MAC=$MAC (waited ${i} tries on /dev/mmcblk0p5)"
else
    MAC=02:00:00:68:0f:01
    log "WARN rescue-net: /dev/mmcblk0p5 MAC unavailable, using compile-time MAC=$MAC"
fi
ip link set eth0 address "$MAC" 2>/dev/null || log "WARN rescue-net: setting eth0 MAC failed"
ip link set eth0 up || log "WARN rescue-net: ip link set eth0 up failed rc=$?"
ip -4 addr add 169.254.124.220/16 dev eth0 2>/dev/null || log "WARN rescue-net: IPv4 link-local add failed (may already exist)"
ip -6 addr add fd00:680::254/64 dev eth0 nodad 2>/dev/null || log "WARN rescue-net: IPv6 fd00:680::254 add failed (may already exist)"
sleep 3
dropbear -R -p [::]:22 -p 0.0.0.0:22 -P /run/dropbear-loader.pid 2>/tmp/dropbear-loader.err
DB_RC=$?
if [ $DB_RC -eq 0 ]; then
    log "OK rescue-ssh: Dropbear listening :22 pid=$(cat /run/dropbear-loader.pid 2>/dev/null)"
else
    log "WARN rescue-ssh: Dropbear failed rc=$DB_RC err=$(tr '\n' ' ' </tmp/dropbear-loader.err)"
fi

# Persistent state lives on the data partition; probe new A/B layout then legacy p19.
DATA_DEV=
log "STEP data-mount: probing /dev/mmcblk0p22 (A/B layout) then /dev/mmcblk0p19 (legacy)"
for dev in /dev/mmcblk0p22 /dev/mmcblk0p19; do
    if [ ! -b "$dev" ]; then
        log "INFO data-mount: $dev does not exist in current partition table"
        continue
    fi
    if mount -t ext4 -o rw "$dev" /data 2>/tmp/mount-data.err; then
        DATA_DEV=$dev
        log "OK data-mount: $dev mounted at /data"
        break
    else
        MRC=$?
        log "ERROR data-mount: mount $dev failed rc=$MRC detail=$(tr '\n' ' ' </tmp/mount-data.err)"
    fi
done

if [ -n "$DATA_DEV" ]; then
    LOG_FILE=$STATE_DIR/loader-last.log
    mkdir -p "$STATE_DIR" 2>/dev/null
    : > "$LOG_FILE" 2>/dev/null
    log "OK diagnostics: loader log persisted to $LOG_FILE"
else
    log "FATAL data-mount: no usable data filesystem; state/A-B cannot be read"
fi

echo ""
echo "=== HG680-KF Loader / rescue ==="
uname -a
log "INFO boot: data_dev=${DATA_DEV:-none} state=$STATE"
rawlog "loader decision: evaluating state"

AB_ACTION=rescue
AB_SLOT=
AB_TRIAL=0
if [ -z "$DATA_DEV" ]; then
    log "FATAL state: skipped because data partition is unavailable; action=rescue"
elif [ ! -x "$AB" ]; then
    log "FATAL state: state engine missing or not executable: $AB; action=rescue"
else
    if [ ! -f "$STATE" ]; then
        INIT_OUT=$("$AB" --state "$STATE" init --slot a --version baseline 2>&1)
        INIT_RC=$?
        if [ $INIT_RC -eq 0 ]; then
            log "WARN state: $STATE missing; initialized active=a version=baseline"
        else
            log "FATAL state: cannot initialize $STATE rc=$INIT_RC detail=$INIT_OUT"
        fi
    fi
    OUT=$("$AB" --state "$STATE" loader-step 2>&1)
    RC=$?
    while IFS= read -r line; do [ -n "$line" ] && rawlog "  [AB] $line"; done <<EOF
$OUT
EOF
    if [ $RC -eq 0 ]; then
        eval "$OUT"
        log "OK state: loader-step rc=0 action=$AB_ACTION slot=${AB_SLOT:-none} trial=$AB_TRIAL tries=${AB_TRIES:-0}"
    else
        log "FATAL state: hg680-ab loader-step failed rc=$RC (corrupt/invalid $STATE); action=rescue"
    fi
fi
rawlog "loader decision: action=$AB_ACTION slot=${AB_SLOT:-none} trial=$AB_TRIAL"

if [ "$AB_ACTION" = boot ]; then
    log "STEP slot-validate: slot=$AB_SLOT trial=$AB_TRIAL"
    case "$AB_SLOT" in
        a) ROOT_DEV=/dev/mmcblk0p18 ;;
        b) ROOT_DEV=/dev/mmcblk0p21 ;;
        *) ROOT_DEV= ;;
    esac
    KERNEL=/data/ab/$AB_SLOT/Image
    DTB=/data/ab/$AB_SLOT/dtb
    SLOT_ERR=
    [ -n "$ROOT_DEV" ] || SLOT_ERR="unknown slot '$AB_SLOT' has no root-device mapping"
    if [ -n "$ROOT_DEV" ] && [ ! -b "$ROOT_DEV" ]; then SLOT_ERR="root device $ROOT_DEV is missing"; fi
    if [ ! -s "$KERNEL" ]; then SLOT_ERR="kernel file missing/empty: $KERNEL"; fi
    if [ ! -s "$DTB" ]; then SLOT_ERR="dtb file missing/empty: $DTB"; fi
    if [ -z "$SLOT_ERR" ]; then
        log "OK slot-validate: root=$ROOT_DEV kernel=$KERNEL ($(wc -c < "$KERNEL") bytes) dtb=$DTB ($(wc -c < "$DTB") bytes)"
        CMD="console=ttyAMA0,115200n8 earlycon=pl011,mmio32,0xf8b00000 ignore_loglevel root=$ROOT_DEV rootfstype=ext4 rootwait rw init=/init $BLKDEVPARTS hg680.slot=$AB_SLOT hg680.trial=$AB_TRIAL"
        printf 'slot=%s\ntrial=%s\n' "$AB_SLOT" "$AB_TRIAL" > "$STATE_DIR/current"
        log "OK marker: wrote $STATE_DIR/current slot=$AB_SLOT trial=$AB_TRIAL"
        sync
        # Arm SP805 before handoff. The driver deliberately does NOT stop on reboot,
        # so the timer survives kexec until the slot health daemon starts feeding.
        if [ -e /dev/watchdog ]; then
            echo 1 > /sys/class/watchdog/watchdog0/nowayout 2>/dev/null
            NRC=$?
            printf '1' > /dev/watchdog 2>/tmp/wdarm.err
            WRC=$?
            if [ $WRC -eq 0 ]; then
                log "OK watchdog: SP805 armed timeout=$(cat /sys/class/watchdog/watchdog0/timeout 2>/dev/null)s nowayout=$(cat /sys/class/watchdog/watchdog0/nowayout 2>/dev/null) state=$(cat /sys/class/watchdog/watchdog0/state 2>/dev/null) (nowayout_write_rc=$NRC)"
            else
                log "WARN watchdog: arm open/write /dev/watchdog failed rc=$WRC detail=$(tr '\n' ' ' </tmp/wdarm.err); a slot hang before health daemon cannot be hardware-reset"
            fi
        else
            log "WARN watchdog: /dev/watchdog absent; hardware stall detection unavailable"
        fi
        log "STEP kexec-load: slot=$AB_SLOT root=$ROOT_DEV"
        if kexec -l "$KERNEL" --dtb="$DTB" --command-line="$CMD" >/tmp/kexec-load.log 2>&1; then
            log "OK kexec-load: slot=$AB_SLOT loaded; executing kexec -e"
            sync
            echo "=== kexec -e -> slot $AB_SLOT ==="
            kexec -e
            KRC=$?
            log "ERROR kexec-exec: kexec -e returned rc=$KRC (unexpected); action=rescue"
        else
            KRC=$?
            log "ERROR kexec-load: slot=$AB_SLOT failed rc=$KRC detail=$(tr '\n' ' ' </tmp/kexec-load.log)"
            if [ "$AB_TRIAL" = 1 ]; then
                BEFORE=$(sed -n 's/^active=//p' "$STATE")
                MARK=$("$AB" --state "$STATE" mark-bad --slot "$AB_SLOT" 2>&1)
                MRC=$?
                log "RECOVERY kexec-load: trial slot=$AB_SLOT marked bad rc=$MRC ($MARK); action=reboot to active=$BEFORE"
                sync
                reboot -f
            else
                log "FATAL kexec-load: active slot=$AB_SLOT failed to load; action=rescue (no automatic downgrade)"
            fi
        fi
    else
        log "ERROR slot-validate: slot=$AB_SLOT unusable reason=$SLOT_ERR"
        if [ "$AB_TRIAL" = 1 ]; then
            BEFORE=$(sed -n 's/^active=//p' "$STATE")
            MARK=$("$AB" --state "$STATE" mark-bad --slot "$AB_SLOT" 2>&1)
            MRC=$?
            log "RECOVERY slot-validate: trial slot=$AB_SLOT marked bad rc=$MRC ($MARK); action=reboot to active=$BEFORE"
            sync
            reboot -f
        else
            log "FATAL slot-validate: active slot=$AB_SLOT unusable; action=rescue"
        fi
    fi
fi

echo "=== Loader RESCUE mode ==="
log "RESCUE: serial shell ready; SSH root@169.254.124.220 or fd00:680::254 or fe80::000:ff:fe68:f01"
log "RESCUE: diagnostics: cat $STATE; cat $LOG_FILE; ls -l /data/ab/a/Image /data/ab/a/dtb /data/ab/b/Image /data/ab/b/dtb; cat /sys/class/watchdog/watchdog0/state"
log "RESCUE: repair state then reboot: $AB --state $STATE status ; $AB --state $STATE mark-bad --slot <a|b>"
exec /bin/sh -i
