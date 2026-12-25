# 04 Rust 服务架构与构建

> 目的：理解并构建盒子的低内存 Rust 控制面。  
> 适用范围：aarch64 Linux musl；所有 crate 零外部依赖（纯 std）。  
> 最后更新：2026-12-26

## 1. 组件一览（源码在 `resources/rust/`）

| crate | 角色 | 关键行为 |
|---|---|---|
| `hg680-ab` | A/B 状态机 | 读状态；begin-trial/commit/mark-bad；记录版本/重试 |
| `hg680-health` | 健康与 watchdog | 打开 `/dev/watchdog` 每2s喂狗；trial健康检查/提交；持续监控端口/服务，失败自重启 |
| `hg680-ota` | OTA 工具 | 校验HMAC/SHA256/e2fsck；写standby；begin-trial；`verify`子命令 |
| `hg680-monitor` | 采样/告警 | 60s采样温度/可用内存/load/磁盘；metrics.csv 5000行轮转；阈值 alerts.log 滞回 |
| `hg680-supervisor` | 服务监督 | 0.5s轮询子进程；自动重启（快速失败退避2s）；日志/PID；优雅关机 |
| `hg680-panel` | 管理面板 | 单二进制静态 musl；内嵌HTML/JS；PBKDF2/会话/CSRF；概览/A-B/OTA上传/日志/防火墙/备份/改密/重启 |
| `hg680-public` | 公网只读演示 | `/`静态页、`/healthz`、`/api/info`；非GET/HEAD→405；8KiB头缓冲+3s超时；并发上限64 |
| `hg680d` | 状态守护 | 读取工厂 MAC、系统状态；仅绑 ULA `[fd00:680::2]:8080` 的只读 HTTP |
| `hg680-init` / `hg680ctl` | 早期历史工具 | 保留参考，非当前必需 |

## 2. 设计原则

- **低内存优先**：零外部 crate、静态 musl、panic=abort、strip、LTO、opt-level=z；面板/监督/监控各几百KiB RSS；
- **单一职责**：health 专门喂狗/health；supervisor 管进程；monitor 只采样；panel 只管理与认证；
- **不把管理面直接放网络**：面板只 loopback；hg680d 只 ULA；SSH 仅 key-only LAN/ULA；
- **可验证**：Rust 代码自带单元测试（哈希/JSON/HMAC向量等）；OTA/服务启停做故障注入。

## 3. 构建

要求：Rust 1.101.x、`aarch64-unknown-linux-musl` target、`rust-lld`（Cargo `.cargo/config.toml` 已设 crt-static）。

```sh
rustup target add aarch64-unknown-linux-musl
cd resources/rust/hg680-panel
cargo test --offline --target x86_64-pc-windows-gnu   # 在Windows验证纯逻辑测试
cargo build --release --offline --target aarch64-unknown-linux-musl
# 产物 target/aarch64-unknown-linux-musl/release/hg680-panel
```

离线工具链可按你的环境准备 `RUSTUP_HOME/CARGO_HOME/TMP/TEMP`，或联网正常 `cargo build`。注意 `hg680-panel/ota/ab/health` 的 `.cargo/config.toml` 只是链接器/目标配置，不是秘密。

## 4. supervisor 与服务启动顺序

`/init`（见 `resources/boot/rootfs_init.sh`）在配置好网络/NTP/nftables 后启动 supervisor；它托管：

1. `hg680-health`（最先启动，喂狗）；
2. `hg680-monitor`；
3. `hg680d`；
4. `hg680-panel`；
5. `dropbear -R -s -T3 -w -E -F -p [::]:22 -p 0.0.0.0:22 -P /run/dropbear.pid`；
6. 可选后续：`hg680-public`（本仓库不强制写入 supervisor，按需自行集成）。

supervisor 日志 `/var/log/hg680-supervisor.log`，退出子进程自动拉起并更新 `/run/<name>.pid`。**不要同时手动启动同一服务**（PID/端口冲突）。

## 5. panel 功能/API 概览

- 静态内嵌页面 `src/index.html`（无外部 CDN）；
- `POST /api/login`：PBKDF2-HMAC-SHA256 验证；同IP失败5次锁300s；成功设置 HttpOnly/SameSite=Strict cookie + CSRF；
- `GET /api/status`：系统/内存/温度/磁盘/A-B/服务/防火墙等；
- `POST /api/logs`：health/loader/nft/ntpd/hg680d/dhcp/dmesg/alerts/metrics/supervisor/monitor/panel/dropbear 等白名单；
- `POST /api/action`：reload_firewall/reboot/backup（需要CSRF）；
- `POST /api/ota/stage`：调用 hg680-ota stage；
- `POST /api/ota/upload?bundle=ota_xxx&file=...`：流式上传四件套（需要登录+CSRF）；
- `POST /api/password`：验证当前密码+新密码≥12位→重盐PBKDF2→原子写panel.conf(0600)→清空全部会话。

## 6. 测试建议

- 对网络服务做畸形请求/慢连接/并发测试；
- 对 supervisor 做 `kill -9` 子服务测试自动拉起；
- 对健康检查做关闭 hg680d/模拟端口失败测试 watchdog；
- 所有测试在串口/备份可用时进行；不要对生产唯一入口做无恢复测试。
