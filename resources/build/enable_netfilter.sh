#!/bin/sh
# Guest-side WHPX build: enable Netfilter + nftables for main A/B kernels.
set -eu
ROOT=/mnt/build
LINUX=$ROOT/linux-6.18.64
OUT=$ROOT/out-headless
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
export ARCH=arm64
export CROSS_COMPILE=aarch64-none-elf-

CFG="$LINUX/scripts/config"
"$CFG" --file "$OUT/.config" \
  --set-str INITRAMFS_SOURCE '' --set-str CMDLINE '' \
  --disable CMDLINE_FORCE --disable CMDLINE_EXTEND \
  --disable WATCHDOG_HANDLE_BOOT_ENABLED \
  --enable NETFILTER --enable NETFILTER_ADVANCED --enable NF_CONNTRACK \
  --enable NETFILTER_NETLINK --enable NF_TABLES --enable NF_TABLES_INET \
  --enable NF_TABLES_IPV4 --enable NF_TABLES_IPV6 --enable NF_TABLES_NETDEV \
  --enable NFT_CT --enable NFT_COUNTER --enable NFT_LIMIT --enable NFT_LOG \
  --enable NFT_REJECT --enable NFT_REJECT_INET --enable NFT_REJECT_IPV4 \
  --enable NFT_REJECT_IPV6 --enable NF_LOG --enable NF_LOG_IPV6 \
  --enable NF_TABLES_SET

make -C "$LINUX" O="$OUT" ARCH=arm64 CROSS_COMPILE="$CROSS_COMPILE" olddefconfig >"$ROOT/nft_config.log" 2>&1
for k in NETFILTER NF_TABLES NF_TABLES_INET NF_TABLES_IPV4 NF_TABLES_IPV6 NFT_CT NFT_LIMIT NFT_COUNTER NF_CONNTRACK; do
    grep -E "^(# )?CONFIG_$k(=| is not set)" "$OUT/.config" || true
done
make -C "$LINUX" O="$OUT" ARCH=arm64 CROSS_COMPILE="$CROSS_COMPILE" -j8 Image >"$ROOT/nft_build.log" 2>&1
echo BUILD_RC=$?
tail -12 "$ROOT/nft_build.log"
ls -lh "$OUT/arch/arm64/boot/Image"
sha256sum "$OUT/arch/arm64/boot/Image"
cp "$OUT/arch/arm64/boot/Image" "$ROOT/main_Image_nft"
