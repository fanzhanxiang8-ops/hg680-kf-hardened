//! Minimal PID 1 for the first headless RAM-boot.
//!
//! It mounts proc/sys/dev, prints evidence to /dev/console (UART), then idles.
//! This is deliberately not a general init: once the kernel+DTS are proven,
//! this is replaced by the real rootfs init (systemd/openrc/BusyBox) and hg680d.

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::raw::{c_char, c_int, c_ulong, c_void};
use std::thread;
use std::time::Duration;

const MS_NODEV: c_ulong = 4;
const MS_NOEXEC: c_ulong = 8;
const MS_NOSUID: c_ulong = 2;

extern "C" {
    fn mount(
        source: *const c_char,
        target: *const c_char,
        fstype: *const c_char,
        flags: c_ulong,
        data: *const c_void,
    ) -> c_int;
}

fn klog(msg: &str) {
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = writeln!(f, "<6>hg680-init: {msg}");
    }
    print!("[hg680-init] {msg}\n");
    let _ = std::io::stdout().flush();
}

fn do_mount(src: &str, target: &str, fstype: &str, flags: c_ulong) {
    let _ = fs::create_dir_all(target);
    let s = CString::new(src).unwrap();
    let t = CString::new(target).unwrap();
    let f = CString::new(fstype).unwrap();
    let rc = unsafe { mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), flags, std::ptr::null()) };
    klog(&format!("mount {fstype} on {target}: rc={rc}"));
}

fn read_trim(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().to_string()
}

fn main() {
    // Ensure stdio exists even if the kernel did not attach /dev/console.
    let _ = fs::create_dir_all("/dev");
    do_mount("proc", "/proc", "proc", MS_NODEV | MS_NOEXEC | MS_NOSUID);
    do_mount("sysfs", "/sys", "sysfs", MS_NODEV | MS_NOEXEC | MS_NOSUID);
    do_mount("devtmpfs", "/dev", "devtmpfs", MS_NOSUID);
    do_mount("tmpfs", "/tmp", "tmpfs", MS_NODEV | MS_NOSUID);

    klog("userspace alive (Rust static PID 1)");
    klog(&format!("kernel: {}", read_trim("/proc/version")));
    klog(&format!("cmdline: {}", read_trim("/proc/cmdline")));
    if let Ok(cpu) = fs::read_to_string("/proc/cpuinfo") {
        let n = cpu.lines().filter(|l| l.starts_with("processor")).count();
        let first_model = cpu
            .lines()
            .find(|l| l.starts_with("CPU part") || l.starts_with("model name") || l.starts_with("Hardware"))
            .unwrap_or("(no model line)");
        klog(&format!("cpu: {n} logical processor(s), {first_model}"));
    }
    if let Ok(net) = fs::read_to_string("/proc/net/dev") {
        for line in net.lines().skip(2) {
            let name = line.split(':').next().unwrap_or("?").trim();
            let stats: Vec<&str> = line.split(':').nth(1).unwrap_or("").split_whitespace().collect();
            if name != "lo" {
                klog(&format!("netdev {name}: rx_bytes={} tx_bytes={}", stats.first().unwrap_or(&"?"), stats.get(8).unwrap_or(&"?")));
            }
        }
    }
    klog(&format!("ipv6 disable_all={}", read_trim("/proc/sys/net/ipv6/conf/all/disable_ipv6")));
    if let Ok(v6) = fs::read_to_string("/proc/net/if_inet6") {
        for l in v6.lines() {
            klog(&format!("if_inet6: {l}"));
        }
    }
    if let Ok(block) = fs::read_to_string("/proc/partitions") {
        for l in block.lines() {
            if l.contains("mmcblk") || l.contains("sd") {
                klog(&format!("block: {l}"));
            }
        }
    }
    if let Ok(usb) = fs::read_to_string("/sys/kernel/debug/usb/devices") {
        klog(&format!("usb devices lines: {}", usb.lines().count()));
    }
    klog("bring-up init done; idling forever (serial log is the evidence)");
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}
