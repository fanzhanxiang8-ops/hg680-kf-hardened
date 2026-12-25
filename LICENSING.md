# Licensing / 许可说明

> 最后更新：2026-12-26

本项目采用分目录许可；如某文件自带不同许可/版权声明，以该文件为准。

| 范围 | 许可 | 说明 |
|---|---|---|
| `resources/rust/**`（全部 Rust 源码、内嵌前端、Cargo.toml） | **AGPL-3.0-or-later** | 各 `Cargo.toml` 声明 `license = "AGPL-3.0-or-later"`；全文见根 `LICENSE` / `LICENSES/AGPL-3.0-or-later.txt` |
| `resources/kernel/01-sp805-no-stop-on-reboot.patch`、`hi3798mv320-thermal.c`、DTS片段、内核配置 | **GPL-2.0**（内核衍生/内核相关材料） | 全文见 `LICENSES/GPL-2.0.txt`；Linux 内核整体 GPL-2.0；上游版权归原作者 |
| `docs/**`、`README.md`（文档） | **CC-BY-4.0** | 全文见 `LICENSES/CC-BY-4.0.txt`；署名请注明 “HG680-KF Hardened contributors” 并附仓库链接 |
| `resources/linux_port/**`、`resources/build/**`、`resources/boot/**`、`resources/panel/**`、`resources/public-service/**`、`resources/tools/**` | **AGPL-3.0-or-later** | 项目自有辅助脚本/配置示例；若引用上游代码，以上游许可为准 |

## 版权与第三方

- Copyright © 2026 HG680-KF Hardened contributors。
- 教程中提到的 Alpine Linux、Linux kernel、Dropbear、OpenDoas、nftables、Rust、Cloudflare/Serveo、海思等名称/项目属于各自权利人；本仓库不包含其官方固件、原厂 blobs、设备备份或闭源工具。
- 本仓库为个人研究/教育用途；按“现状”提供，不附带任何适销性/特定用途/不侵权担保。刷机有风险，责任自负。
