//! hg680d — small, dependency-free daemon for a headless HG680-KF server.
//!
//! Scope:
//!   * read the factory wired MAC from the deviceinfo partition (ASCII at offset 0)
//!   * optionally apply it to an Ethernet interface (needs `ip`, run as root)
//!   * expose read-only health/status over a tiny HTTP server (no TLS here; use
//!     SSH / an SSH tunnel or put a reverse proxy in front for remote access)
//!   * collect CPU temperature, load, memory, eMMC and USB storage counters
//!
//! No external crates: builds for aarch64-unknown-linux-musl with just rustc/cargo.

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_DEVICEINFO: &str = "/dev/mmcblk0p5";
const DEFAULT_IFACE: &str = "eth0";
const DEFAULT_BIND: &str = "0.0.0.0:8080";

#[derive(Clone, Debug)]
struct Config {
    deviceinfo: PathBuf,
    iface: String,
    bind: String,
    apply_mac: bool,
    once: bool,
    interval_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            deviceinfo: PathBuf::from(DEFAULT_DEVICEINFO),
            iface: DEFAULT_IFACE.to_string(),
            bind: DEFAULT_BIND.to_string(),
            apply_mac: false,
            once: false,
            interval_secs: 15,
        }
    }
}

fn usage() -> ! {
    eprintln!(
        "hg680d — headless HG680-KF server daemon (Rust)\n\
         \n\
         USAGE:\n  hg680d [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --deviceinfo PATH   raw deviceinfo partition/backup [default: {DEFAULT_DEVICEINFO}]\n\
           --iface NAME        Ethernet interface [default: {DEFAULT_IFACE}]\n\
           --bind ADDR:PORT    HTTP listen address [default: {DEFAULT_BIND}]\n\
           --apply-mac         apply the factory MAC to --iface at startup (needs root + ip)\n\
           --once              print one status snapshot as JSON and exit\n\
           --interval SECS     refresh interval for cached status [default: 15]\n\
           --help, --version\n\
         \n\
         HTTP endpoints: /healthz, /status (read-only).\n\
         For security the listener is a status endpoint only; manage the box over SSH."
    );
    std::process::exit(2);
}

fn parse_args() -> Config {
    let mut cfg = Config::default();
    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => usage(),
            "--version" | "-V" => {
                println!("hg680d {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--deviceinfo" => cfg.deviceinfo = PathBuf::from(it.next().unwrap_or_else(|| usage())),
            "--iface" => cfg.iface = it.next().unwrap_or_else(|| usage()),
            "--bind" => cfg.bind = it.next().unwrap_or_else(|| usage()),
            "--apply-mac" => cfg.apply_mac = true,
            "--once" => cfg.once = true,
            "--interval" => {
                cfg.interval_secs = it
                    .next()
                    .unwrap_or_else(|| usage())
                    .parse()
                    .unwrap_or_else(|_| usage())
            }
            other => {
                eprintln!("unknown argument: {other}");
                usage();
            }
        }
    }
    if cfg.interval_secs == 0 {
        cfg.interval_secs = 1;
    }
    cfg
}

fn read_text(path: &str) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// The factory `deviceinfo` partition starts with 17 ASCII bytes: `AA:BB:CC:DD:EE:FF`.
fn read_factory_mac(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    if data.len() < 17 {
        return None;
    }
    let s = std::str::from_utf8(&data[..17]).ok()?;
    let mac = s.trim_matches('\0').to_ascii_uppercase();
    if mac.len() != 17 {
        return None;
    }
    let groups: Vec<&str> = mac.split(':').collect();
    if groups.len() != 6
        || groups
            .iter()
            .any(|g| g.len() != 2 || !g.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return None;
    }
    Some(mac)
}

fn apply_mac(iface: &str, mac: &str) -> Result<(), String> {
    let out = Command::new("ip")
        .args(["link", "set", "dev", iface, "address", mac])
        .output()
        .map_err(|e| format!("cannot run ip: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "ip link set failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn read_thermal_c() -> Vec<(String, String)> {
    let mut v = Vec::new();
    let Ok(rd) = fs::read_dir("/sys/class/thermal") else {
        return v;
    };
    let mut names: Vec<_> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("thermal_zone"))
        })
        .collect();
    names.sort();
    for p in names {
        let Some(raw) = read_trim(&p.join("temp")) else { continue };
        let Ok(milli) = raw.parse::<i64>() else { continue };
        let zone = read_trim(&p.join("type")).unwrap_or_else(|| "unknown".to_string());
        v.push((zone, format!("{:.1}", milli as f64 / 1000.0)));
    }
    v
}

fn read_meminfo() -> (u64, u64) {
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    if let Ok(txt) = fs::read_to_string("/proc/meminfo") {
        for line in txt.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = rest.trim().split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = rest.trim().split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
            }
        }
    }
    (total_kb / 1024, avail_kb / 1024)
}

/// IPv6 addresses of one interface, read from `/proc/net/if_inet6`.
/// Linux keeps the hex address there even when userspace has no `ip` command.
fn read_ipv6_addrs(iface: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(txt) = fs::read_to_string("/proc/net/if_inet6") else {
        return out;
    };
    for line in txt.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 || f[5] != iface {
            continue;
        }
        let hex = f[0];
        if hex.len() != 32 {
            continue;
        }
        let mut groups = Vec::with_capacity(8);
        let mut ok = true;
        for i in 0..8 {
            match u16::from_str_radix(&hex[i * 4..i * 4 + 4], 16) {
                Ok(v) => groups.push(format!("{:x}", v)),
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let Some(prefix) = f.get(2) else { continue };
        let Ok(plen) = u8::from_str_radix(prefix, 16) else { continue };
        out.push(format!("{}/{}", groups.join(":"), plen));
    }
    out.sort();
    out
}

fn ipv6_enabled() -> bool {
    read_text("/proc/sys/net/ipv6/conf/all/disable_ipv6")
        .map(|v| v == "0")
        .unwrap_or(false)
}

fn block_mib(name: &str) -> Option<u64> {
    let raw = read_trim(&PathBuf::from(format!("/sys/block/{name}/size")))?;
    let sectors: u64 = raw.parse().ok()?;
    Some(sectors.saturating_mul(512) / (1024 * 1024))
}

fn list_usb_disks() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir("/sys/block") else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("sd") {
            continue;
        }
        let is_usb = fs::canonicalize(e.path().join("device"))
            .map(|p| p.to_string_lossy().contains("usb"))
            .unwrap_or(false);
        if !is_usb {
            continue;
        }
        let mib = block_mib(&name).unwrap_or(0);
        out.push(format!("\"{name}\":{{\"mib\":{mib}}}"));
    }
    out.sort();
    out
}

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

fn collect_status(cfg: &Config, mac: Option<&str>, mac_error: Option<&str>, started: u64) -> String {
    let uptime = read_text("/proc/uptime").unwrap_or_else(|| "0 0".to_string());
    let uptime_s = uptime.split_whitespace().next().unwrap_or("0");
    let load = read_text("/proc/loadavg").unwrap_or_else(|| "0 0 0".to_string());
    let load3: Vec<&str> = load.split_whitespace().take(3).collect();
    let (mem_total, mem_avail) = read_meminfo();
    let oper = read_text(&format!("/sys/class/net/{}/operstate", cfg.iface)).unwrap_or_else(|| "unknown".to_string());
    let carrier = read_text(&format!("/sys/class/net/{}/carrier", cfg.iface)).unwrap_or_else(|| "?".to_string());
    let rx = read_text(&format!("/sys/class/net/{}/statistics/rx_bytes", cfg.iface)).unwrap_or_else(|| "0".to_string());
    let tx = read_text(&format!("/sys/class/net/{}/statistics/tx_bytes", cfg.iface)).unwrap_or_else(|| "0".to_string());
    let emmc = block_mib("mmcblk0").unwrap_or(0);
    let mut temps = String::new();
    for (i, (name, c)) in read_thermal_c().into_iter().enumerate() {
        if i > 0 {
            temps.push(',');
        }
        temps.push_str(&format!("\"{}\":{}", json_escape(&name), c));
    }
    let usb = list_usb_disks().join(",");
    let v6addrs: Vec<String> = read_ipv6_addrs(&cfg.iface)
        .iter()
        .map(|a| format!("\"{}\"", json_escape(a)))
        .collect();
    let mac_json = mac.map(|m| format!("\"{m}\"")).unwrap_or_else(|| "null".to_string());
    let err_json = mac_error.map(|e| format!("\"{}\"", json_escape(e))).unwrap_or_else(|| "null".to_string());
    format!(
        "{{\
         \"service\":\"hg680d\",\"version\":\"{}\",\"now_unix\":{},\"started_unix\":{},\
         \"uptime_secs\":{},\"load\":[{},{},{}],\
         \"memory_mib\":{{\"total\":{mem_total},\"available\":{mem_avail}}},\
         \"thermal_c\":{{{temps}}},\
         \"ethernet\":{{\"iface\":\"{}\",\"operstate\":\"{}\",\"carrier\":\"{}\",\"rx_bytes\":{},\"tx_bytes\":{}}},\
         \"ipv6\":{{\"enabled\":{},\"addresses\":[{}]}},\
         \"factory_mac\":{mac_json},\"mac_error\":{err_json},\
         \"emmc_user_mib\":{emmc},\"usb_disks\":{{{usb}}}\
         }}",
        env!("CARGO_PKG_VERSION"),
        now_secs(),
        started,
        uptime_s,
        load3.first().copied().unwrap_or("0"),
        load3.get(1).copied().unwrap_or("0"),
        load3.get(2).copied().unwrap_or("0"),
        json_escape(&cfg.iface),
        json_escape(&oper),
        json_escape(&carrier),
        rx.trim(),
        tx.trim(),
        ipv6_enabled(),
        v6addrs.join(",")
    )
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn handle(mut stream: TcpStream, snapshot: String) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut req = [0u8; 2048];
    let n = stream.read(&mut req).unwrap_or(0);
    let first = String::from_utf8_lossy(&req[..n]);
    let path = first
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");
    let (status, ctype, body): (&str, &str, String) = match path {
        "/healthz" => ("200 OK", "application/json", "{\"status\":\"ok\"}\n".to_string()),
        "/status" | "/" => ("200 OK", "application/json", format!("{snapshot}\n")),
        _ => ("404 Not Found", "application/json", "{\"error\":\"not found\"}\n".to_string()),
    };
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn main() {
    let cfg = parse_args();
    let mac = read_factory_mac(&cfg.deviceinfo);
    let mut mac_error: Option<String> = None;
    if mac.is_none() {
        mac_error = Some(format!("no valid factory MAC in {}", cfg.deviceinfo.display()));
    }
    if cfg.apply_mac {
        match &mac {
            Some(m) => match apply_mac(&cfg.iface, m) {
                Ok(()) => eprintln!("[hg680d] applied factory MAC to {}: {}", cfg.iface, m),
                Err(e) => {
                    eprintln!("[hg680d] WARNING: {e}");
                    mac_error = Some(e);
                }
            },
            None => eprintln!("[hg680d] WARNING: cannot apply MAC: {}", mac_error.as_deref().unwrap_or("unknown")),
        }
    }
    let started = now_secs();
    let snapshot = collect_status(&cfg, mac.as_deref(), mac_error.as_deref(), started);
    if cfg.once {
        println!("{snapshot}");
        return;
    }
    let listener = match TcpListener::bind(&cfg.bind) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[hg680d] cannot bind {}: {e}", cfg.bind);
            std::process::exit(1);
        }
    };
    eprintln!("[hg680d] listening on http://{} (read-only status); iface={}", cfg.bind, cfg.iface);
    let cache = std::sync::Arc::new(std::sync::RwLock::new(snapshot.clone()));
    {
        let cache = cache.clone();
        let cfg = cfg.clone();
        let mac = mac.clone();
        let mac_error = mac_error.clone();
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(cfg.interval_secs));
            let s = collect_status(&cfg, mac.as_deref(), mac_error.as_deref(), started);
            if let Ok(mut w) = cache.write() {
                *w = s;
            }
        });
    }
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        let snap = cache.read().map(|s| s.clone()).unwrap_or_else(|_| snapshot.clone());
        thread::spawn(move || handle(stream, snap));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_factory_mac() {
        let mut raw = vec![0u8; 64];
        raw[..17].copy_from_slice(b"02:00:00:68:0F:01");
        let p = env::temp_dir().join("hg680d_test_deviceinfo.bin");
        fs::write(&p, &raw).unwrap();
        assert_eq!(read_factory_mac(&p).as_deref(), Some("02:00:00:68:0F:01"));
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn rejects_bad_mac() {
        let mut raw = vec![0u8; 64];
        raw[..17].copy_from_slice(b"not-a-mac-address");
        let p = env::temp_dir().join("hg680d_test_bad_deviceinfo.bin");
        fs::write(&p, &raw).unwrap();
        assert_eq!(read_factory_mac(&p), None);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn escapes_json() {
        assert_eq!(json_escape("a\"b\\c\n"), "a\\\"b\\\\c\\n");
    }

    #[test]
    fn ipv6_hex_formatting() {
        // helper logic mirror of read_ipv6_addrs
        let hex = "20010db8000000000000000000000001";
        let mut groups = Vec::new();
        for i in 0..8 {
            groups.push(format!("{:x}", u16::from_str_radix(&hex[i * 4..i * 4 + 4], 16).unwrap()));
        }
        assert_eq!(groups.join(":"), "2001:db8:0:0:0:0:0:1");
    }
}
