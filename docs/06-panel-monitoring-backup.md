# 06 面板使用、监控、备份与日志轮转

> 目的：给出面板安全访问、改密/OTA、监控告警、备份恢复的操作步骤。  
> 适用范围：已部署 Rust 服务的 HG680-KF。  
> 最后更新：2026-12-26

## 1. 面板通过 SSH 隧道访问

面板只监听盒子 `127.0.0.1:8080`。在管理PC执行（示例）：

```powershell
# 1) 建立本地 18080 -> 盒子 127.0.0.1:8080 的加密隧道；保持窗口开启
ssh -4 -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -i "$env:USERPROFILE\.ssh\id_ed25519_hg680" -L 127.0.0.1:18080:127.0.0.1:8080 ops@192.168.10.161
# 2) 浏览器打开 http://127.0.0.1:18080/
```

Windows 示例启动器见 `resources/panel/HG680-Panel-Example.cmd`，使用前修改 USER/HOST/KEY。

首次登录后请立即在“修改密码”页改掉初始密码（≥12位随机）。修改后旧会话/旧密码立即失效。

## 2. 面板功能地图

- **概览**：温度、内存GB/%、load、uptime、A/B、nftables、watchdog、磁盘、健康日志；
- **A/B 槽与 OTA**：显示 active/trial/good/版本/可用 bundle；对 `/data/ota_*` 执行 Stage 到 standby；提供“立即备份配置/重载防火墙/重启系统”；
- **OTA 上传**：选择 manifest/Image/dtb/rootfs.ext4 四件套→生成 `/data/ota_<时间戳>/`→列表刷新后点 Stage；上传必须manifest已签名；
- **服务与网络**：服务 RUNNING/PID/RSS、eth0 状态/IPv4/IPv6 地址；
- **防火墙**：table inet hg680 加载/策略状态、重载规则；
- **日志**：health/loader/nft/ntpd/hg680d/udhcpc/udhcpc6/dhcp-launcher/alerts/metrics/monitor/supervisor/panel/dropbear/dmesg；
- **修改密码**：当前密码+新密码+确认。

> 重载防火墙会按 `/etc/nftables.nft` 重新加载；任何后续手工 `nft add` 的 live 演示规则会丢失。

## 3. hg680-monitor 监控/告警

由 supervisor 托管：`hg680-monitor --interval 60 --data-dir /data/.hg680`。

指标文件 `/data/.hg680/metrics.csv`：

```text
epoch,temp_c,mem_available_kb,load1,root_used_pct,data_used_pct
```

- 每60秒一行；达到5000行（约3.5天）轮转为 `metrics.1.csv`，限制eMMC写入；
- 告警 `/data/.hg680/alerts.log`，只在状态变化时写（带滞回）：
  - 温度 ≥75℃ WARNING，≥85℃ CRITICAL；<72℃恢复；
  - 可用内存 <150000KiB WARNING；>200000KiB恢复；
  - `/data` 使用率≥85% WARNING；<80%恢复；
- 当前是本地告警；要生产使用可接 webhook/外部 Uptime 监控（自行扩展）。

示例查看：

```sh
tail -20 /data/.hg680/metrics.csv
cat /data/.hg680/alerts.log
```

## 4. 配置备份

`hg680-backup.sh` → `/data/backups/hg680-config-<UTC>.tar.gz`：

- `/data/backups` 0700 root，归档0600；保留最新7份；
- 包含：ab-state/current/last_time/panel.conf/ota.key/loader-last.log/hg680-release/nftables.nft/doas.conf/passwd/group/shadow/dropbear host keys/root与ops authorized_keys；
- **备份包含敏感秘密**：只放root-only本地/加密离线介质，不进Git/公开网盘；
- 面板 A/B 页有“立即备份配置”；ops 可 `doas /usr/local/bin/hg680-backup`；
- 建议额外定期拉到另一台机器/离线盘做异地备份，并定期在隔离环境演练恢复。

## 5. 公网/ops 日志轮转

当以非root ops 运行公网演示时，日志目录 `/home/ops/public/logs` 0700，日志文件0600。`logrotate-public.sh`：

- 每60秒检查 `public.log/public6.log/serveo.log/dbclient.log/cloudflared.log`；
- 超过1MiB（`LOG_LIMIT` 可调）执行 copytruncate：复制到 `.log.1`（保留1份）后原文件清空，不重启持fd进程；
- 调试可 `LOG_LIMIT=10 ./logrotate-public.sh --once`；
- 轮转守护需在重启后重新拉起（可合入你的 supervisor/ops启动脚本）。

## 6. 日常检查清单

```sh
hg680-diag                       # 期望末尾 OK: no local problem detected
cat /data/.hg680/ab-state        # active/trial/good
nft list chain inet hg680 input  # 规则
df -h / /data
cat /proc/loadavg; head -3 /proc/meminfo; cat /sys/class/thermal/thermal_zone0/temp
```

异常优先看：`/var/log/hg680-supervisor.log`、`/var/log/hg680-health.log`、`/var/log/hg680-monitor.log`、journal/dmesg。
