# 03 Alpine rootfs、A/B 状态机与签名 OTA

> 目的：说明系统槽管理、trial/commit/回退、OTA 写入与签名流程。  
> 适用范围：已建立 A/B 和 Loader 的 HG680-KF 设备。  
> 最后更新：2026-12-26

## 1. rootfs 与引导结果

- 两个 rootfs 槽：A=p18（1200M），B=p21（1024M）；内核 Image/DTB 放 `/data/ab/{a,b}/`；
- Loader（p20 主/备）负责早期初始化、A/B 标记/救援网络与启动；
- 状态文件 `/data/.hg680/ab-state`（字段示例）：

```text
format=1
active=a
trial=
tries=0
max_tries=3
good_a=1
good_b=1
version_a=...
version_b=...
```

- Loader 引导标记 `/data/.hg680/current`；`hg680-ab` 读写状态并负责 `begin-trial`/`commit`/`mark-bad`。
- 健康提交：新槽 trial 启动后 `hg680-health` 监控 SSH/服务/watchdog/启动时长，约35s健康则 commit；失败或超重试则回退 active 槽。

## 2. OTA bundle 目录

一个 bundle 目录示例（放在 `/data/ota_<name>/`）：

```text
manifest
Image          # 内核 Image
dtb            # 匹配 DTB
rootfs.ext4    # 新 rootfs 镜像
```

manifest 示例（`<...>` 为占位，真实值必须是你自己构建文件的 SHA256）：

```ini
version=v1-test
kernel=Image
dtb=dtb
rootfs=rootfs.ext4
sha256_kernel=<64hex>
sha256_dtb=<64hex>
sha256_rootfs=<64hex>
hmac_sha256=<64hex>
```

## 3. HMAC-SHA256 签名

设备密钥：`/data/.hg680/ota.key`（32字节随机值的64位hex + 换行，权限0600，root only；离线备份；不要提交仓库）。

签名内容（规范串，按固定顺序/换行）：

```text
version=<version>
kernel=<Image>
dtb=<dtb>
rootfs=<rootfs.ext4>
sha256_kernel=<lowercase hex>
sha256_dtb=<lowercase hex>
sha256_rootfs=<lowercase hex>
```

生成 manifest 哈希后运行：

```sh
python3 resources/tools/sign_ota_bundle.py --bundle /path/to/ota_bundle --key /path/to/ota.key
```

脚本会在 manifest 末尾添加/替换 `hmac_sha256=`。

## 4. 校验/写入流程（hg680-ota）

`hg680-ota stage --bundle DIR --state /data/.hg680/ab-state --ab-root /data/ab --rootfs-a /dev/mmcblk0p18 --rootfs-b /dev/mmcblk0p21`

安全顺序（源码 `resources/rust/hg680-ota`）：

1. 解析 manifest，拒绝路径分隔/`..`/未知键/格式错；
2. 校验 `hmac_sha256`（缺失/不匹配/密钥缺失均拒绝）；
3. 计算 Image/dtb/rootfs 的 SHA256 并与 manifest 比对；
4. 只允许写入 **standby** 槽（不能覆盖 active）；
5. 原子复制内核/DTB 到 `/data/ab/<standby>/`，写 rootfs 到 standby 分区并 fsync；
6. 对 standby rootfs 做 `e2fsck -f`（或工具支持的只读/修复检查）；
7. 调用 `hg680-ab begin-trial --slot <standby>` 武装 trial，返回成功；
8. 重启后由 Loader/health 完成 trial/commit 或自动回退。

验证签名可单独运行：

```sh
hg680-ota verify --bundle /path/to/bundle --key /data/.hg680/ota.key
```

## 5. 安全注意

- 当前是**对称 HMAC**：root 被攻破即可读 key 伪造 bundle；不等价于离线 Ed25519 公钥签名；
- 面板上传接口需要登录+CSRF，bundle/file 白名单、单文件≤512MiB、流式写 `.upload` 临时文件后 fsync+rename；
- 不要把 active rootfs 设备传给 `--rootfs-a/--rootfs-b` 的对应错槽；脚本参数错误可能覆盖错误设备，务必核对；
- 不提供原厂/本机镜像；请自行制作/签名并先备份。

## 6. 故障注入/回退自测（在安全条件下）

- 备用槽放坏内核/错误 Image → kexec/启动失败 → Loader 标记 bad/回 active；
- 新槽挂起/服务不健康 → watchdog/health 超时重启 → trial 计数到上限 → `retry_exhausted` 回 active；
- 主 Loader 损坏 → U-Boot 从备份 Loader raw 启动（需事先写好主/备）；
- 每次测试前备份 `/data`、ab-state、串口/救援网络可用。

> 详细实现见本仓库 `resources/rust/hg680-ab`、`hg680-health`、`hg680-ota`、`hg680-supervisor`，以及本机归档原始手册（未公开）。
