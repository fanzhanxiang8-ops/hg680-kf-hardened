#!/bin/sh
# Guest-side WHPX build: kexec + SP805 watchdog + watchdog sysfs.
set -eu
ROOT=/mnt/build
LINUX=$ROOT/linux-6.18.64
OUT=$ROOT/out-headless
DTS=$LINUX/arch/arm64/boot/dts/hisilicon/hg680kf-ny23v0n-headless.dts
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
export ARCH=arm64
export CROSS_COMPILE=aarch64-none-elf-

"$LINUX/scripts/config" --file "$OUT/.config" \
    --enable KEXEC --enable KEXEC_FILE --enable KEXEC_FILE_LOAD \
    --enable ARM_SP805_WATCHDOG --enable WATCHDOG_SYSFS --enable WATCHDOG

if ! grep -q 'watchdog@f8a2c000' "$DTS"; then
    cp "$DTS" "$ROOT/hg680kf.dts.before_watchdog"
    awk -v fn="$ROOT/dts_watchdog_node.txt" '
        /^[[:space:]]*uart0: serial@f8b00000 \{/ && !done {
            while ((getline line < fn) > 0) print line
            close(fn); done=1
        }
        { print }
    ' "$DTS" > "$DTS.new"
    mv "$DTS.new" "$DTS"
fi
grep -n 'watchdog@f8a2c000\|arm,sp805-wdt\|timeout-sec' "$DTS"

make -C "$LINUX" O="$OUT" ARCH=arm64 CROSS_COMPILE="$CROSS_COMPILE" olddefconfig >"$ROOT/kexec_wdt_config.log" 2>&1
for k in KEXEC ARM_SP805_WATCHDOG WATCHDOG WATCHDOG_SYSFS; do
    grep -E "^(# )?CONFIG_$k(=| is not set)" "$OUT/.config" || true
done
make -C "$LINUX" O="$OUT" ARCH=arm64 CROSS_COMPILE="$CROSS_COMPILE" -j8 Image hisilicon/hg680kf-ny23v0n-headless.dtb >"$ROOT/kexec_wdt_build.log" 2>&1
echo BUILD_RC=$?
tail -14 "$ROOT/kexec_wdt_build.log"
ls -lh "$OUT/arch/arm64/boot/Image" "$OUT/arch/arm64/boot/dts/hisilicon/hg680kf-ny23v0n-headless.dtb"
sha256sum "$OUT/arch/arm64/boot/Image" "$OUT/arch/arm64/boot/dts/hisilicon/hg680kf-ny23v0n-headless.dtb"
