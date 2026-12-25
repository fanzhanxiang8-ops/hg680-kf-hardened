# Rust userland for headless HG680-KF server

Architecture decision (2026-12-25):

* **Linux kernel + SoC drivers stay C** (mainline Linux, minimal DTS derived from
  `HELPMEEADICE/HG680KD-Mainline` + original `p_dtbo.bin` of this Jiangsu
  `HG680-NY23V-0N` board). Rust-for-Linux is not used for CRG/SDHCI/GMAC/xHCI.
* **Rust** is used for box-specific userland and host-side tooling.

## hg680d (on-box daemon, first milestone)

`hg680d` is a dependency-free static Rust binary for `aarch64-unknown-linux-musl`.
It:

* reads the factory wired MAC from the first 17 ASCII bytes of the `deviceinfo`
  partition/backup (validated as `XX:XX:XX:XX:XX:XX`);
* with `--apply-mac` runs `ip link set dev <iface> address <MAC>` (root);
* collects `/proc/uptime`, `/proc/loadavg`, `/proc/meminfo`,
  `/sys/class/thermal/thermal_zone*/temp`, Ethernet operstate/carrier/counters
  and eMMC/USB block sizes;
* reports IPv6 state: `/proc/sys/net/ipv6/conf/all/disable_ipv6` and all
  addresses/prefixes for `--iface` parsed from `/proc/net/if_inet6` under
  `"ipv6":{"enabled":...,"addresses":[...]}` (the box is primarily an IPv6
  server);
* serves a read-only HTTP status endpoint (`/healthz`, `/status`) with a small
  std-only HTTP/1.1 implementation; management is intended over SSH, no auth is
  implemented on the status port (bind to LAN/localhost or tunnel via SSH).

Build (already verified in this workspace):

```sh
export RUSTUP_HOME=<workspace>/tools/rust/rustup
export CARGO_HOME=<workspace>/tools/rust/cargo
cd rust/hg680d
cargo build --release --offline --target aarch64-unknown-linux-musl
```

Output: `rust/hg680d/dist/hg680d-aarch64-linux-musl` — AArch64 static ELF,
~482 KB, no interpreter/dynamic dependencies. `cargo check --tests` passes;
the unit tests for MAC parsing and JSON escaping compile for the target and
will run once a Linux userspace/box is available.

Example usage inside the target Linux rootfs:

```sh
hg680d --deviceinfo /dev/mmcblk0p5 --iface eth0 --apply-mac --bind 0.0.0.0:8080
curl http://<box-ip>:8080/status
```

## Planned

* `hg680ctl` — host-side Rust rewrite of the Python flash/backup/TFTP/serial
  tooling. **Done (2026-12-25):** dependency-free `verify`, `crc32`, `mac`,
  and `tftp-serve` (WRQ upload + RRQ download). U-Boot serial flasher in Rust
  is the remaining piece (currently still Python while hardware bring-up
  continues).
* On-box integration: systemd unit (or BusyBox init script) for `hg680d`,
  Dropbear/OpenSSH for SSH, minimal Debian/Buildroot rootfs.

## hg680ctl (host toolbox, first milestone)

Zero-dependency Rust CLI, compiled for both targets:

* `dist/hg680ctl-x86_64-windows-gnu.exe` (269,824 bytes) — runs natively on this
  Windows host. Built with `--target x86_64-pc-windows-gnu -C linker=rust-lld
  -C link-self-contained=yes`; official `rust-std` + `rust-mingw` tarballs were
  installed manually into `tools/rust/rustup/.../lib/rustlib/x86_64-pc-windows-gnu`
  because rustup's target download stalled in this network.
* `dist/hg680ctl-aarch64-linux-musl` (355,416 bytes) — for the box rootfs.

Commands:

```text
hg680ctl verify <backup-dir>   # verify every *.crc sidecar against its image
hg680ctl crc32 <file>
hg680ctl mac <deviceinfo>
hg680ctl tftp-serve --root DIR [--read-root DIR] --allow IP|CIDR [--port 6969]
hg680ctl version
```

Verified on real data (Rust implementation, not Python):

* `cargo test --target x86_64-pc-windows-gnu`: 3 passed, 0 failed.
* `verify tools/hg680-kf/work/emmc-backup`: **20 OK, 0 BAD**.
* `verify tools/hg680-kf/work/orig-backup-part`: **15 OK, 0 BAD** (800 MiB
  backup-partition chunks).
* Rust `tftp-serve` live loopback test (not the Python server):
  * RRQ `p_logo.bin` 10 MiB → byte-exact, 0.40 s
  * RRQ `p_fastboot.bin` 2 MiB → byte-exact, 0.08 s
  * WRQ 300,000-byte random file, 205 blocks → server-side file byte-exact, 0.51 s
  * `cargo test --target x86_64-pc-windows-gnu`: **6 passed, 0 failed**
* Binary hashes after TFTP addition:
  * `dist/hg680ctl-x86_64-windows-gnu.exe` 334,336 bytes,
    sha256 `066c09dbde48021cbca3d213451ad60202444e903b751b0e61125c715941b7cb`
  * `dist/hg680ctl-aarch64-linux-musl` 433,816 bytes,
    sha256 `5e035dccc13f492d47c861a6c117fb40b9ceeb9b8be03ef7ccfca4f85eb9eadf`

A 1 MiB stack buffer overflowed the default Windows stack with rust-lld; the
reader buffer is now heap-allocated and verified on the full 271 MiB + 800 MiB
sets.

## Environment status

* Linux kernel/DTS build still needs a Linux host. WSL is not installed on this
  Windows and `wsl --install --no-distribution` / winget user-scope WSL install
  both failed under the current restricted session. Next option: portable QEMU
  user-mode Linux build VM, or user-provided Linux SSH host.
