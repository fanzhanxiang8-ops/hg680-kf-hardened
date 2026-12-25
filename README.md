# HG680-KF Hardened · 低内存 Linux / Rust 控制面教程

> 个人研究项目，非海思/运营商官方固件。把 Hi3798MV320 机顶盒改造成带 A/B 自愈、nftables 防火墙、Rust 面板、监督守护和监控备份的轻量 IPv6 服务器。
>
> **本仓库只包含脱敏教程和必要源码/脚本资源**：不包含原厂固件、eMMC/分区备份、设备序列号、真实密钥、密码、真实 IP/MAC、现场日志或第三方工具二进制。刷机有变砖风险，请先完整备份并准备串口/救援手段。

## 适用硬件与验证范围

- FiberHome HG680-KF（板型 HG680-NY23V-0N 一类）
- Hi3798MV320，4×ARMv8 小核，2GiB RAM，16GiB eMMC，100Mbps eth0
- 验证内核：Linux 6.18.64，`#24`，Alpine/musl aarch64 rootfs
- 主要验证结果：A/B OTA、watchdog/thermal、nftables 默认拒绝、SSH key-only+root 禁用、`ops`+doas、Rust 单二进制面板、PBKDF2/CSRF、监控/备份、HMAC OTA、可复现发布归档

不同批次板卡（DDR/eMMC/PHY/分区/DTB）可能不同，**不要直接套用别的机器的分区镜像或固件**。

## 功能特性

- **A/B 双 rootfs + p20 Loader 主/备 + p15 回退**：坏内核/坏 rootfs/挂起可回退
- **nftables 默认拒绝入站**：只放行 LAN IPv4/IPv6 ULA-link-local SSH、DHCP 回包、必要 ICMPv6、ULA hg680d 和按需演示端口
- **SSH 收敛**：Dropbear `-R -s -T3 -w`（禁密码、最多3次尝试、禁 root 直接登录）；`ops` uid1000 仅公钥 + 受控 doas
- **Rust 低内存服务**：ab / health / ota / hg680d / monitor / supervisor / panel / public
- **云控制台式面板**：单二进制内嵌前端、无数据库/Node/Go；PBKDF2 登录、改密、A/B 与 OTA、流式上传、日志/防火墙/备份/概览
- **面板默认回环 + SSH 隧道**：不在 LAN/公网直接开放 HTTP 管理面
- **OTA 完整性**：manifest HMAC-SHA256 + 文件 SHA256 + e2fsck + standby-only + trial/commit
- **监控/备份**：60s metrics、阈值 alerts、日志轮转、配置备份 tar.gz、可复现构建归档

## 仓库结构

```text
README.md
docs/
  01-hardware-and-backup.md     硬件、UART/U-Boot、分区、原厂备份
  02-kernel-and-dts.md          内核配置/构建、thermal/DTS、SP805、kexec DTB
  03-rootfs-ab-ota.md           Alpine rootfs、A/B 状态机、OTA 签名流程
  04-rust-services.md           Rust crate 职责、supervisor、构建
  05-security-hardening.md      nftables/SSH/ops+doas/面板/OTA 安全与残余风险
  06-panel-monitoring-backup.md 面板使用、SSH 隧道、监控告警、备份、日志轮转
  07-public-service.md          公网只读 Rust 服务、Tunnel/IPv6 演示、测试记录
  08-runbook-pitfalls-roadmap.md 运维手册、踩坑、路线图与许可说明
resources/
  rust/                         脱敏后的 Rust 源码（无 target/dist）
  kernel/                       最终内核config、thermal驱动、DTS片段、SP805补丁
  build/                        kexec watchdog / nftables 内核配置脚本
  boot/                         rootfs init / Loader rescued init 脚本（示例MAC）
  linux_port/                   nftables规则、doas、备份、diag、hooks、shutdown等
  panel/                        面板隧道入口示例（需改 IP/用户名/私钥路径）
  public-service/               公网演示启动与日志轮转脚本
  tools/                        OTA manifest签名工具
```

## 快速开始（新手路线）

1. 读 `docs/01-hardware-and-backup.md`，准备串口、备份原厂 eMMC/Loader/U-Boot env，**先不要刷机**；
2. 读 `docs/02-kernel-and-dts.md`，理解内核/DTB/Loader/watchdog 依赖；
3. 读 `docs/03-rootfs-ab-ota.md`，在已有 work area 里熟悉 A/B 状态与 OTA；
4. 读 `docs/05-security-hardening.md`，部署 nftables、ops+doas、禁用 root SSH；
5. 面板：把 `resources/panel/HG680-Panel-Example.cmd` 的 USER/HOST/KEY 换成自己的，走 SSH 隧道访问 `127.0.0.1:18080`；
6. 监控/备份：`resources/linux_port/hg680-backup.sh` 等；详见 `docs/06-panel-monitoring-backup.md`。

## 必须自己准备的秘密（本仓库故意不提供）

- SSH 密钥对（`ops` 专用，建议 passphrase）
- 面板 PBKDF2 配置（用户名/盐/哈希/迭代数，权限0600）
- OTA HMAC 密钥（32字节随机hex，权限0600，离线备份）
- 自己的设备 MAC/IPv6/公网隧道/域名配置

示例中的 `192.168.10.161`、`2001:db8:680:7850::10`、`02:00:00:68:0f:01`、`<REDACTED...>` 都是文档占位/示例值。

## 重要安全与法律提醒

- 这是个人实验/研究教程，不保证适用于所有硬件批次/运营商；刷机、写 eMMC/OTP 风险自负；
- 物理 UART/U-Boot 通常完全控制设备；机箱/串口必须物理安全；
- 不要把管理面板/SSH 直接暴露公网；无域名时用 SSH 隧道，公网业务需 HTTPS/域名/反代并逐端口审计；
- 本仓库不提供绕过运营商/DRM/他人设备的方法；请只操作自己拥有的设备。

## License

- **Rust 源码**（`resources/rust/**`）：**AGPL-3.0-or-later**（各 Cargo.toml 已声明；根 `LICENSE` 为 AGPLv3 全文）；
- **内核补丁/thermal 驱动/DTS/内核配置**（`resources/kernel/**`）：**GPL-2.0**（`LICENSES/GPL-2.0.txt`）；
- **文档**（`README.md`、`docs/**`）：**CC-BY-4.0**（`LICENSES/CC-BY-4.0.txt`，署名 “HG680-KF Hardened contributors” + 仓库链接）；
- **项目自有脚本/配置示例**（`resources/linux_port`、`build`、`boot`、`panel`、`public-service`、`tools`）：**AGPL-3.0-or-later**。

完整分目录说明见 [`LICENSING.md`](LICENSING.md)。若某文件自带不同版权/许可声明，以该文件为准。
