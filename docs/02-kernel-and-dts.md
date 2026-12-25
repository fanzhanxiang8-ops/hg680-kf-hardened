# 02 内核、DTS、thermal/watchdog 与 kexec

> 目的：说明为何/如何重建定制内核并保持 watchdog/thermal/kexec 正确工作。  
> 适用范围：Linux 6.18.x 主线 + HG680-KF DTS 的参考流程；不保证所有补丁/配置自动适用。  
> 最后更新：2026-12-26

## 1. 目标配置

参考最终 config：`resources/kernel/kernel.config.final` / `.gz`。

关键项（通过运行内核 `/proc/config.gz` 核对过）：

```text
CONFIG_CMDLINE=""
CONFIG_NETFILTER=y
CONFIG_NF_TABLES=y
CONFIG_NF_TABLES_INET=y
CONFIG_NF_TABLES_IPV4=y
CONFIG_NF_TABLES_IPV6=y
CONFIG_NF_CONNTRACK=y
CONFIG_NFT_LIMIT=y
CONFIG_THERMAL=y
CONFIG_KEXEC_CORE=y
CONFIG_KEXEC_FILE=y
CONFIG_HOTPLUG_CPU=y
CONFIG_WATCHDOG_HANDLE_BOOT_ENABLED 关闭
```

动态 cmdline 由 Loader（`chosen/bootargs`）传入；主槽内核不要设置固定 `CONFIG_CMDLINE_FORCE`，否则 A/B 分区参数可能失效。

## 2. 构建环境

推荐在 x86_64 Linux（或 Windows WHPX/QEMU Alpine VM）中交叉编 aarch64：

- 工具链：`gcc-aarch64-none-elf` / binutils / make / flex / bison / bc / perl / openssl-dev / elfutils-dev / dtc / cpio / xz / zstd / kmod / e2fsprogs / nftables；
- 内核源码：linux-6.18.64 解压到独立目录；输出目录 `out-headless`；
- 不要在盒子上编内核（CPU/内存/eMMC都不够）。

## 3. 驱动与补丁

### 3.1 thermal 驱动

把 `resources/kernel/hi3798mv320-thermal.c` 加入 `drivers/thermal/`，在 `drivers/thermal/Makefile` 加：

```make
obj-$(CONFIG_THERMAL) += hi3798mv320_thermal.o
```

最终 config 中确保 THERMAL 已启用，DTS 添加 thermal-sensor 与 trips（参考 `resources/kernel/dts_thermal_sensor.txt`、`dts_thermal_zones.txt`）。

### 3.2 SP805 watchdog 不因 kexec 停止

主线 `drivers/watchdog/sp805_wdt.c` 的 probe 会调用 `watchdog_stop_on_reboot(&wdt->wdd)`。Loader 已打开 watchdog，kexec 到主内核后不能让它因该调用停下/不喂狗。

应用参考补丁：

```text
resources/kernel/01-sp805-no-stop-on-reboot.patch
```

补丁核心是删除 `watchdog_stop_on_reboot()`, 并在内核 config 关闭 `WATCHDOG_HANDLE_BOOT_ENABLED`，由用户态 `hg680-health` 每2秒喂狗（SP805 timeout=10s）。

## 4. DTS 修改

以 HG680-KF 的 headless DTS 为基线（不同内存/PHY/板型需自己适配）：

1. 在 `soc` 节点加入 SP805 watchdog 节点（`resources/kernel/dts_watchdog_node.txt`）；
2. 在根节点加入 thermal-zones（`dts_thermal_zones.txt`）；
3. 在 `soc` 的 ranges 之后加入 thermal-sensor@f8a23028（`dts_thermal_sensor.txt`）；
4. 保留 eMMC/SDHCI/GMAC/FEPHY/ необходимые pinmux；不要盲目删未知节点；
5. 编译后检查 `/proc/device-tree/soc/thermal-sensor@f8a23028`、`/sys/class/thermal/thermal_zone0`、`/sys/class/watchdog/watchdog0`。

参考验证：

```text
cat /sys/class/thermal/thermal_zone0/temp   # 例如 39000 = 39℃
cat /sys/class/watchdog/watchdog0/state     # active/identity sp805-wdt
cat /proc/cmdline
```

## 5. 配置脚本与构建

`resources/build/enable_kexec_watchdog.sh` 与 `enable_netfilter.sh` 是本项目使用的配置片段参考；在不同源码树上需要按实际 Kconfig 名称/菜单调整。典型：

```sh
make ARCH=arm64 CROSS_COMPILE=aarch64-none-elf- O=out-headless defconfig
# 合入/resources/kernel/kernel.config.final 或逐项启用
scripts/config --file out-headless/.config ...
make ARCH=arm64 CROSS_COMPILE=aarch64-none-elf- O=out-headless olddefconfig
make ARCH=arm64 CROSS_COMPILE=aarch64-none-elf- O=out-headless -j$(nproc) Image dtbs
```

生成物一般为 `out-headless/arch/arm64/boot/Image` 与对应 `.dtb`。

## 6. kexec 与 Loader 的关键坑

- `kexec_file_load` **不支持传 `--dtb`**；主槽内核继承 Loader 的内核启动 DTB；
- 因此修改了 thermal/watchdog/设备树节点时，必须**同步重新打包 Loader uImage**，让 Loader 自带更新后的 DTB；否则主内核看不到节点；
- Loader 内核使用自己的固定 cmdline（`CMDLINE_FORCE=y`）建立 A/B/分区参数；主内核则使用 `CONFIG_CMDLINE=""` 动态接收；
- Loader uImage 文件大小/CRC/SHA 要记录并双份写入 p20 主/备 raw；
- 不要靠“单独更新主槽 Image/DTB”解决所有 DTS 变化：涉及 Loader 侧早期资源（watchdog/rescue/thermal 早期）必须更新 Loader。

## 7. 验证顺序

1. 在备用 A/B 槽做 trial（不要覆盖当前 good 槽）；
2. 记录内核版本/启动日志 `dmesg`、thermal/watchdog/ethtool/eMMC 探测；
3. health 35s 健康检查通过提交；失败由 Loader/watchdog 回退；
4. 用实际主/备 Loader 作故障注入测试（只在已备份、串口可用时）；
5. 保存最终 `/proc/config.gz` 与构建产物 SHA256 到发布归档。

## 8. 未提供/未保证

本仓库不包含厂商原厂内核/闭源 blobs/原厂固件、原机 DTB dump、Loader 镜像或 eMMC 原始备份；不同板型的内存/PHY/eMMC 适配需要自行分析。教程是参考经验，不是对所有批次的兼容保证。
