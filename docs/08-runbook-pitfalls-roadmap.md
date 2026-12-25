# 08 运维速查、踩坑、路线图与许可

> 目的：收尾手册：常用命令、已知坑、后续路线、许可提醒。  
> 适用范围：部署后的日常维护/二次开发。  
> 最后更新：2026-12-26

## 1. 常用运维命令

```sh
# ops SSH（示例；具体IP/key按自己）
ssh -4 -i ~/.ssh/id_ed25519_hg680 ops@192.168.10.161

# 健康检查/诊断
/usr/local/bin/hg680-diag             # 或 doas hg680-diag
cat /data/.hg680/ab-state
cat /data/.hg680/metrics.csv | tail -10
cat /data/.hg680/alerts.log

# 配置/状态备份（root权限）
doas /usr/local/bin/hg680-backup

# 优雅关机/重启（SIGTERM服务->sync->reboot/poweroff）
doas /usr/local/bin/hg680-shutdown reboot
doas /usr/local/bin/hg680-shutdown poweroff

# nft规则检查/重载
doas /usr/sbin/nft list chain inet hg680 input
doas /usr/sbin/nft -f /etc/nftables.nft

# OTA签名校验
doas /usr/local/bin/hg680-ota verify --bundle /path/to/bundle
```

## 2. 踩坑清单（真实项目经验）

1. **kexec_file_load 不支持 `--dtb`**：主槽继承 Loader DTB；改 DTS 同步重封 Loader uImage；
2. **SP805 watchdog 在 kexec 时被驱动停止**：删除 `watchdog_stop_on_reboot`，Loader武装+health 2s喂狗；关闭 WATCHDOG_HANDLE_BOOT_ENABLED；
3. **DHCPv6 `/128` 不固定**：续租会变 `::6/::7/...`；不要当服务地址；用 ULA 或 SLAAC+DDNS；
4. **health 端口误判**：面板与hg680d都监听8080时，`listening(8080)`要把面板当hg680d；改成只认 `/proc/net/tcp6` 的8080；
5. **本机8080冲突**：管理PC上Caddy/其他服务占用8080会让SSH本地转发静默失败，浏览器打开的是别的服务（404 Not Found）；用18080并加 `ExitOnForwardFailure=yes`；
6. **scp 不可用**：Alpine最小rootfs可能没有sftp-server；用 `ssh 'cat > file'` 或 `tar | ssh tar -xf -`；
7. **ops非交互 PATH很短**：`/usr/local/bin` 可能不在PATH；建 symlink 或在脚本用绝对路径；
8. **SSH新连接限速**：nft `10/minute burst 5`；密集连接会超时，等待/复用一个连接；
9. **BusyBox wget 不支持HTTPS**：会报 `socketpair: Address family not supported`；用 `ssl_client` 或静态TLS客户端；
10. **Windows OpenSSH 私钥ACL**：复制到其他盘后继承权限导致 `bad permissions`；用 PowerShell `Set-Acl` 仅保留当前用户；不要把私钥ACL设为继承；
11. **Cloudflare Quick Tunnel 429 / Serveo 10分钟过期**：免账号方案不适合生产；Serveo浏览器警告、URL变化；
12. **root SSH禁用后系统冻结**：ops+doas不能改`/etc`/系统二进制；新服务/自启需要串口或OTA rootfs；
13. **公网无上限线程风险**：公网Rust服务必须限制并发（本项目64）+读写超时；慢连接仍可能短时503，需按业务评估；
14. **日志轮转不能mv活动文件**：进程持有fd会继续写旧inode；用copytruncate；
15. **live nft规则不持久化**：`nft add`在重启/重载`/etc/nftables.nft`后丢失；需写规则文件（root）或启动脚本重新添加；
16. **C盘空间**：完整构建VM/固件备份很大；归档/VM放D盘或外置盘。

## 3. 故障排查顺序

1. 电源/串口/启动日志/能否进U-Boot；
2. Loader主/备启动、active/trial/good状态；
3. 串口/救援网络能否进Loader shell；p15原厂回退；
4. 主系统起来后：`hg680-diag`→supervisor/health/monitor日志；
5. 网络：`nft list ruleset`/`ip -br a`/路由/DNS/是否被速率限制；
6. 面板：确认隧道本地端口无占用+`ExitOnForwardFailure`；再看panel.conf/当前密码；
7. 磁盘/温度/电源/UPS。

## 4. 后续路线（可贡献方向）

- 离线 Ed25519 OTA 公钥签名替代对称HMAC；
- 真正的常驻PID1/服务监督整合（替代shell init）；
- 公网业务：域名+Let's Encrypt/Cloudflare Named Tunnel+自动续期、非root服务、WAF/限速；
- 外部监控/告警/日志集中化、异地备份自动同步；
- 规范的长时满载温升/可靠性报告、内核/依赖CVE跟踪；
- 更多板型/批次DTS/驱动适配、自动化安装/救援镜像；
- 面板国际化/更细权限/审计日志、2FA；
- 测试套件：Rust单元/集成/fuzz、OTA签名负向测试、网络边界回归。

## 5. 贡献与许可

- 本仓库教程/脚本/源码来自个人研究；不同硬件批次需自行验证；
- 上游内核/驱动/第三方工具保留其各自许可；本仓库未包含原厂固件/闭源 blobs/设备备份；
- 本项目采用分目录许可：Rust 源码 **AGPL-3.0-or-later**；内核补丁/thermal驱动/DTS/内核配置 **GPL-2.0**；文档 **CC-BY-4.0**；项目自有脚本/配置 **AGPL-3.0-or-later**；详见根 `LICENSE`、`LICENSING.md`、`LICENSES/`；
- 提交贡献前请确认你有权按相应许可提交，且不要提交来源不明/专有固件、设备备份或任何密钥/凭据。
