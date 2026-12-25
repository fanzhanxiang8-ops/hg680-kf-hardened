# 07 公网只读演示服务、免费 Tunnel 与 IPv6 直连

> 目的：给出一个低内存 Rust 只读公网演示的最小实践，并记录真实踩坑/测试。  
> 适用范围：个人测试/演示；不是生产公网业务方案。  
> 最后更新：2026-12-26

## 1. hg680-public 设计

源码：`resources/rust/hg680-public`（纯std，静态aarch64 musl）。路由：

```text
GET /             -> 内嵌介绍页
GET /healthz      -> {"ok":true,"service":"hg680-public","version":"1.0.0","time":...}
GET /api/info     -> 服务/版本/运行角色
HEAD ...          -> 同GET但无body
其他方法          -> 405
其他路径/穿越     -> 404
```

安全限制：无登录/上传/后台；8KiB请求头缓冲；读/写超时3s；并发上限64，超限503；只读无状态。以专用非root用户（如 `ops`）运行，二进制放 `/home/ops/public/bin/`。

## 2. 方案A：免费 SSH 反向隧道（Serveo 示例）

- Serveo 可用 Dropbear `dbclient` 或 OpenSSH 客户端建立 `-R 80:127.0.0.1:8081 serveo.net`，获得 `https://<random>.serveousercontent.com`；
- **真实教训**：匿名免费隧道仅约 **10分钟**，日志会写 `anonymous tunnels last 10 minutes`；过期后URL 502，进程退出/僵尸；浏览器可能先显示 Serveo Browser Warning；URL每次随机；第三方可见转发流量，无SLA；
- 由于这些限制，Serveo只适合临时演示，不适合正式长期公网服务。正式使用应使用自有域名/账号的 Cloudflare Named Tunnel、VPS反代或正规云。

## 3. 方案B：Cloudflare Quick Tunnel（免账号，但可能429）

- `cloudflared tunnel --no-autoupdate --url http://127.0.0.1:8081` 可获 `*.trycloudflare.com` HTTPS；
- 实测家庭共享出口申请时返回 `quick tunnel provisioning failed with status 429`（IPv4/IPv6两次均429），未作为默认；
- 官方 `cloudflared` release二进制下载后务必核对官方SHA256（镜像可能被篡改）。

## 4. 方案C：直接 IPv6 HTTP 演示（临时）

- 在非root用户运行第二实例：`hg680-public --bind '[::]:8082'`；
- nft live规则（仅全球单播，限速）：

```text
ip6 saddr 2000::/3 tcp dport 8082 ct state new limit rate 60/minute burst 20 packets accept
```

- 仅开放8082；22/8080/8081继续DROP；8082是**明文HTTP**，不要跑登录/上传/敏感信息；
- live规则不在 `/etc/nftables.nft`，重启/重载防火墙丢失；需在启动脚本中用权限重新添加；
- IPv6前缀可能变化（SLAAC地址依赖前缀；DHCPv6 /128非固定）；直连务必外部WAN实测，路由器/运营商可能默认封入站。

## 5. 启动/日志轮转脚本

`resources/public-service/start-public.sh`：启动回环8081、`[::]:8082`、Serveo dbclient、nft规则（需你的doas/nft权限配置）、`logrotate-public.sh`；路径/用户按需修改。

`logrotate-public.sh`：默认1MiB copytruncate转 `.log.1`，60s循环，日志目录0700/文件0600。

## 6. 实测安全测试摘要（示例二进制原版）

- 方法限制：POST/PUT/DELETE/OPTIONS/CONNECT →405；
- `/../../etc/passwd`、编码穿越、`%00`、大小写路径、9000字节URI/乱码方法→404/405，无崩溃；
- 9000字节请求头被8KiB读缓冲截断，内存有界；
- 70个慢半开连接：64槽占用后额外6个立即503；槽满时健康请求短时503（约29ms内返回），3s超时释放后恢复200；
- 300请求/24并发：全部200，总0.52s，p99/avg约40–50ms（局域网/SSH隧道测试环境）；
- 测试后服务健康。

## 7. 生产化还差什么

固定域名/可信证书、稳定隧道/反代、开机自启（supervisor/init集成）、外部监控/告警、异地备份、应用内容与访问控制、DDoS防护、长期稳定性/渗透测试。**不要把本Demo当成可直接承载敏感业务的公网服务器。**
