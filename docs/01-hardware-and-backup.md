# 01 硬件、启动链与原厂备份

> 目的：了解 HG680-KF 的硬件/分区/U-Boot/备份与救援边界。  
> 适用范围：只操作自有设备、刷机前准备。  
> 最后更新：2026-12-26

## 1. 硬件概况

- SoC：Hi3798MV320（4×ARMv8 小核，带 AES/SHA/CRC 指令加速）
- 内存：2GiB（2,023,804KiB 识别量，约1.93GiB；无 swap）
- 存储：16GiB eMMC（eMMC 5.x 等级，实际 `/data` 约11.7GiB）
- 网络：eth0 100Mbps full duplex；支持 IPv6 SLAAC/DHCPv6
- 温度：SoC 内部 thermal zone（raw mC，如39000=39℃），无风扇/无 cpufreq DVFS
- 典型空载：38–40℃，整机 used 约25MiB；峰值/长时散热需自己压测

不同板型/批次可能 eMMC 容量、PHY、DDR 不同；先读板卡丝印/原厂参数，不要跨机刷备份。

## 2. 串口与 U-Boot

- 需要 3.3V TTL UART（TX/RX/GND；板载测试点/排针位置随板卡，自己核对板卡照片/丝印并测电压，不要接5V）；
- 常见 U-Boot 操作：查看 `printenv`、`version`、`mmc list`、`part list mmc 0`；**在未备份前不要随意 `saveenv`/写 env**；
- 启动链示例（不同 env 可能不同）：`run loader_bootcmd;run loader_bootcmd_bak;run usb_bootcmd;run tftp_rescue;run stock_bootcmd`；
- 原厂 env 原文应完整保存到离线介质，至少不要覆盖/擦除 FASTBOOT/BootArgs/BootArgsBak/recovery/deviceinfo/securestore/atf/baseparam/pqparam/dtbo/logo/logobak/dfx/recoverybak/boot/misc/trustedcore 等分区。

## 3. 典型分区布局（以本机改造为例，供理解，不要照抄）

| 分区 | 大小/位置 | 说明 |
|---|---|---|
| fastboot | 2M | 原厂 fastboot 镜像 |
| bootargs / bootargsbak | 各512K | 原厂内核参数 |
| recovery / recoverybak | 19M / 20M | 原厂/改造 recovery |
| deviceinfo | 2M | 工厂 MAC/序列等信息（敏感！） |
| securestore | 8M | 原厂安全存储 |
| atf | 2M | ARM Trusted Firmware |
| baseparam / pqparam | 各8M | 画面/校准参数 |
| dtbo | 2M | 设备树 overlay |
| logo / logobak | 各10M | 开机画面 |
| dfx | 20M | 原厂调试 |
| boot | 60M | 原厂 boot（改造后可能改用 Loader 方案） |
| misc | 20M | misc |
| trustedcore | 20M | 原厂可信核 |
| rootfsA (p18) | 1200M | 改造 rootfs 槽 A |
| kernelB (p19) | 64M | 预留 raw 槽 |
| loader (p20) | 128M | 改造 Loader 主/备 raw |
| rootfsB (p21) | 1024M | 改造 rootfs 槽 B |
| data (p22) | 余量约11.7G | ext4 持久数据/OTA/备份 |

实际写入前请以自己机器的 `part list`、原厂备份和分区表为准。

## 4. 备份优先级（改装前必须完成）

1. **U-Boot env 原文**（串口 `printenv` 到文本/日志）；
2. **整机 eMMC 原始备份**：通过 U-Boot/TFTP/USB 或原厂工具，逐分区导出并合并备份，存到两台以上离线介质；
3. **关键分区单独备份**：deviceinfo/securestore/atf/trustedcore/dtbo/logo/recovery/boot/bootargs 等；
4. **原厂 OTA/recovery 包/刷机工具/分区 XML** 保存；
5. 记录 MAC/序列号（不要发到公开仓库）、eMMC 型号、板卡照片、串口接线照片；
6. 备份 SHA256 清单并至少做一次恢复验证（在隔离环境/确认救援可用后再刷）。

```text
示例备份清单（文件名仅示例）：
  uboot-env.original.txt
  emmc-full-backup.img
  p_boot.bin / p_recovery.bin / p_deviceinfo.bin / ...
  original-ota.zip
  SHA256SUMS
```

## 5. 救援通道

- Loader 主份损坏：U-Boot 可尝试从 Loader 备份 raw 启动；需要提前把主/备 Loader 都写好；
- Loader 救援模式：常见静态 IPv4/ULA/link-local SSH、TFTP 服务、串口 shell；不同版本地址可自定义，必须提前记录；
- p15/stockboot/原厂 boot 回退：保留旧内核/原厂 recovery，作为最后手段；
- USB/TFTP/串口救援环境在新路由器下可能不直接可用；最可靠是保留串口或可控测试网络；
- **没有实测过的“一键刷回原厂”不要当保证**：备份+原厂工具+正确分区表+串口才是底线。

## 6. eMMC 注意事项

- 单 eMMC 无冗余/无 RAIS；A/B 只保护系统槽，不保护 `/data`；
- 频繁大量写日志/数据库会加速磨损；本教程监控采用60s采样、日志按大小轮转；
- 部分板卡 eMMC 控制器有已知兼容性/初始化问题（以你的板卡与原厂资料为准），刷写失败可能导致无法启动；
- 刷机/写分区前确保供电稳定；有条件用 UPS/充满电笔记本/可靠电源，避免刷写中断。
