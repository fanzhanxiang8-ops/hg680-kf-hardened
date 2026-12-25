# 05 安全加固与残余风险

> 目的：给出可复用的默认拒绝、SSH非root、面板loopback、OTA完整性配置。  
> 适用范围：个人自用/研究；不是合规/生产安全认证。  
> 最后更新：2026-12-26

## 1. nftables 默认拒绝

参考规则：`resources/linux_port/hg680-nftables.nft`（`table inet hg680`）。核心思路：

```text
input policy drop; forward policy drop; output accept
accept only:
  lo
  established,related；drop invalid
  udp 67->68 (DHCPv4 reply), udp 547->546 (DHCPv6 reply)
  ICMPv6: unreachable/packet-too-big/time-exceeded/param-problem/echo-request + ND (RS/RA/NS/NA)
  LAN IPv4 RFC1918/link-local -> tcp/22, ct state new, limit 10/minute burst 5
  IPv6 ULA/link-local -> tcp/22, ct state new, limit 10/minute burst 5
  tcp/22 drop（其他来源明确丢弃）
  IPv6 ULA -> tcp/8080 (hg680d status)
```

**不要**加 `LAN→panel:8080`；面板默认只 loopback，通过 SSH 本地转发访问。公网 IPv6 SSH 不放行；如未来运营公网服务，只逐条放行所需端口并加限速/上游防护。

加载/验证：

```sh
nft -c -f /etc/nftables.nft      # 语法检查
nft -f /etc/nftables.nft         # 应用
nft list chain inet hg680 input
```

## 2. SSH 收敛

- Dropbear 参数：`-R`（自动生成 hostkey）、`-s`（禁密码）、`-T 3`（最多3次认证尝试）、`-w`（禁 root 登录）、`-E -F`（stderr日志/前台，便于 supervisor 管理）；
- 只允许 key-only 公钥；建议私钥有 passphrase，客户端私钥权限仅本人可读（Windows OpenSSH 会检查 ACL：只允许 owner SYSTEM Administrators 等，不能继承 Authenticated Users）；
- 创建 `ops` 用户：uid1000，shell `/bin/sh`，密码字段锁定 `!`，home/.ssh 0700，authorized_keys 0600；
- root SSH 最终禁用后，系统文件维护需物理串口或预设 OTA；这是有意的安全权衡。

## 3. ops + doas 最小权限

参考 `resources/linux_port/doas.conf`：只允许 `ops` 免密以 root 运行明确路径（diag/ab/ota/backup/shutdown/nft）。

注意：

- `doas` 规则最好进一步加 `args` 限制；本项目最初只限制命令路径，ops 仍可使用 nft/ota/shutdown 等管理能力；
- 不要把 doas 授权成任意 `/bin/sh`；
- `ops` 的 SSH 私钥泄露等于管理权限泄露（但 root SSH 仍禁）。

## 4. 面板安全

- 仅 `--bind 127.0.0.1:8080`；LAN/公网无法直接访问；
- PBKDF2-HMAC-SHA256，20000轮，16字节随机盐，32字节 hash，配置 `panel.conf` 0600；
- 随机会话 cookie `HttpOnly; SameSite=Strict; Path=/; Max-Age=43200`；内存会话12小时；
- 随机 CSRF token；所有写操作校验 cookie+CSRF；
- 同一IP失败5次锁300秒；成功登录清零；
- 改密后重新随机盐/哈希、原子替换配置、清空全部会话；
- 登录/页面/日志等前端输出用转义函数防XSS；无外部资源/CDN；
- PC端隧道示例用本地18080（若本机8080被占用会导致浏览器打到别的服务返回404）。

## 5. OTA签名

- 见 `docs/03-rootfs-ab-ota.md`；HMAC key root0600，不进入公开仓库/面板前端/日志；
- 未签名/错误签名拒绝 stage；SHA256/e2fsck 防损坏。

## 6. 公网Rust服务加固（可选Demo）

- 只读GET/HEAD静态/健康；无上传/登录/管理接口；
- 读缓冲8KiB、读/写超时3s、并发槽64，超限503；
- 在公网前加 Cloudflare/Serveo等TLS隧道时注意第三方可见流量/过期/警告页；不要通过公开隧道传密码或私密数据；
- 若直接开 IPv6端口（如演示8082），只能是临时只读演示：明文HTTP、nft仅允许global unicast且限速；生产需域名+TLS+反向代理/上游防护。

## 7. 残余风险（诚实清单）

1. 物理UART/U-Boot/Loader root shell通常无认证，无Secure Boot；物理安全是前提；
2. OTA HMAC是对称密钥，root可读可伪造；不等价离线公钥签名；
3. 家族宽带不适合抗流量型DDoS；无UPS/RTC/远程冷启动；
4. 单eMMC无RAID/ECC；配置备份需异地；
5. 无IDS/IPS/2FA/集中审计/外部告警；doas/nft限速只是基础；
6. 自研Rust面板/公网HTTP解析器未经专业渗透/长期fuzz；请自行审计后再公网；
7. 面板/管理密钥、归档、`panel.conf`、`ota.key`、SSH私钥/authorized_keys、deviceinfo/原厂备份、现场日志等绝不要提交Git。
