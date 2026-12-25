//! Tiny A/B health agent + SP805 watchdog feeder (zero external crates).
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Proc, ExitCode};
use std::thread;
use std::time::{Duration, Instant};

struct Cfg {
    state: PathBuf,
    current: PathBuf,
    watchdog: PathBuf,
    ab: PathBuf,
    interval: u64,
    commit_after: u64,
    fail_grace: u64,
    once: bool,
}
impl Default for Cfg {
    fn default() -> Self {
        Self { state: "/data/.hg680/ab-state".into(), current: "/data/.hg680/current".into(),
               watchdog: "/dev/watchdog".into(), ab: "/usr/local/bin/hg680-ab".into(),
               interval: 2, commit_after: 35, fail_grace: 45, once: false }
    }
}

fn read_trim(p: &Path) -> String { fs::read_to_string(p).unwrap_or_default().trim().to_string() }

#[derive(Debug, PartialEq, Eq)]
struct Current { slot: String, trial: bool }
fn parse_current(text: &str) -> Option<Current> {
    let mut slot = String::new(); let mut trial = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("slot=") { slot = v.trim().to_string(); }
        if let Some(v) = line.strip_prefix("trial=") { trial = Some(v.trim() == "1"); }
    }
    if (slot == "a" || slot == "b") { Some(Current { slot, trial: trial? }) } else { None }
}

fn carrier_up(iface: &str) -> bool {
    let c = read_trim(Path::new(&format!("/sys/class/net/{iface}/carrier")));
    let s = read_trim(Path::new(&format!("/sys/class/net/{iface}/operstate")));
    c == "1" && s == "up"
}

/// true if any IPv4/IPv6 socket is LISTEN (state 0A) on `port`.
fn listening(port: u16) -> bool {
    let needle = format!(":{port:04X}");
    for name in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(text) = fs::read_to_string(name) {
            for line in text.lines().skip(1) {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() > 3 && cols[3] == "0A" {
                    // local_address is e.g. 00000000000000000000000000000000:0016
                    let la = cols[1];
                    if la.to_ascii_uppercase().ends_with(&needle) { return true; }
                }
            }
        }
    }
    false
}

/// true only if an IPv6 socket is LISTEN on `port` (hg680d binds ULA fd00:680::2:8080).
fn listening6(port: u16) -> bool {
    let needle = format!(":{port:04X}");
    if let Ok(text) = fs::read_to_string("/proc/net/tcp6") {
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() > 3 && cols[3] == "0A" && cols[1].to_ascii_uppercase().ends_with(&needle) { return true; }
        }
    }
    false
}

fn log(logf: &mut Option<File>, up: Duration, msg: &str) {
    let line = format!("[{:>6.1}s] {msg}\n", up.as_secs_f64());
    print!("{line}"); let _ = std::io::stdout().flush();
    if let Some(f) = logf { let _ = f.write_all(line.as_bytes()); let _ = f.flush(); }
}

fn parse_args() -> Result<Cfg, String> {
    let mut c = Cfg::default(); let a: Vec<String> = env::args().skip(1).collect(); let mut i = 0;
    while i < a.len() {
        let val = a.get(i+1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--state" => { c.state = val.into(); i += 1; }
            "--current" => { c.current = val.into(); i += 1; }
            "--watchdog" => { c.watchdog = val.into(); i += 1; }
            "--ab" => { c.ab = val.into(); i += 1; }
            "--interval" => { c.interval = val.parse().map_err(|_| "bad --interval")?; i += 1; }
            "--commit-after" => { c.commit_after = val.parse().map_err(|_| "bad --commit-after")?; i += 1; }
            "--fail-grace" => { c.fail_grace = val.parse().map_err(|_| "bad --fail-grace")?; i += 1; }
            "--once" => c.once = true,
            "--help" | "-h" => { println!("hg680-health [--state FILE] [--current FILE] [--watchdog DEV] [--commit-after SECS] [--interval SECS] [--once]"); std::process::exit(0); }
            x => return Err(format!("unknown arg {x}")),
        }
        i += 1;
    }
    Ok(c)
}

fn main() -> ExitCode {
    let cfg = match parse_args() { Ok(c) => c, Err(e) => { eprintln!("hg680-health: {e}"); return ExitCode::from(2); } };
    let _ = fs::create_dir_all("/var/log");
    let mut logf = OpenOptions::new().create(true).append(true).open("/var/log/hg680-health.log").ok();
    let up = Instant::now();
    let cur = fs::read_to_string(&cfg.current).ok().and_then(|t| parse_current(&t));
    match &cur {
        Some(c) => log(&mut logf, up.elapsed(), &format!("boot slot={} trial={}", c.slot, c.trial)),
        None => log(&mut logf, up.elapsed(), "no current-boot marker; watchdog-only mode"),
    }
    log(&mut logf, up.elapsed(), &format!("config: state={} current={} watchdog={} commit_after={}s fail_grace={}s interval={}s",
        cfg.state.display(), cfg.current.display(), cfg.watchdog.display(), cfg.commit_after, cfg.fail_grace, cfg.interval));
    let mut wd = OpenOptions::new().write(true).open(&cfg.watchdog).ok();
    if let Some(f) = wd.as_mut() {
        let _ = f.write_all(b"1"); let _ = f.flush();
        let wstate = read_trim(Path::new("/sys/class/watchdog/watchdog0/state"));
        let wtimeout = read_trim(Path::new("/sys/class/watchdog/watchdog0/timeout"));
        let wnowayout = read_trim(Path::new("/sys/class/watchdog/watchdog0/nowayout"));
        log(&mut logf, up.elapsed(), &format!("OK watchdog: opened {} -> feeding every {}s (state={} timeout={}s nowayout={})", cfg.watchdog.display(), cfg.interval.max(1), wstate, wtimeout, wnowayout));
    } else {
        log(&mut logf, up.elapsed(), &format!("ERROR watchdog: cannot open {}; hardware stall/reset protection is NOT active (check SP805 driver/sysfs)", cfg.watchdog.display()));
    }
    if cfg.once { return ExitCode::SUCCESS; }
    let trial_slot = cur.as_ref().filter(|c| c.trial).map(|c| c.slot.clone());
    let mut committed = trial_slot.is_none();
    let mut attempts = 0u32;
    let mut mon_checks = 0u32;
    let mut mon_fail = 0u32;
    let mut mon_warned = false;
    let commit_at = Duration::from_secs(cfg.commit_after);
    let abort_at = commit_at + Duration::from_secs(cfg.fail_grace);
    loop {
        if let Some(f) = wd.as_mut() { let _ = f.write_all(b"."); let _ = f.flush(); }
        let el = up.elapsed();
        if let Some(slot) = &trial_slot {
            if !committed && el >= commit_at {
                let car = carrier_up("eth0");
                let ssh = listening(22);
                let daemon = listening6(8080);
                if car && ssh && daemon {
                    attempts += 1;
                    let out = Proc::new(&cfg.ab).args(["--state", &cfg.state.to_string_lossy(), "commit", "--slot", slot]).output();
                    if let Ok(o) = &out { if o.status.success() {
                        log(&mut logf, el, &format!("trial slot {slot} HEALTHY (carrier=1 ssh=22 daemon=8080) -> COMMITTED active={slot}"));
                        committed = true; continue;
                    }}
                    log(&mut logf, el, &format!("ERROR commit: attempt {attempts}/3 failed for slot {slot}: {:?}", out.err().map(|e| e.to_string())));
                    if attempts >= 3 { log(&mut logf, el, "ERROR recovery: 3 commit attempts failed -> reboot -f for Loader rollback"); let _ = Proc::new("/sbin/reboot").arg("-f").status(); }
                } else if el >= abort_at {
                    let mut failed = Vec::new();
                    if !car { failed.push("eth0 carrier/operstate down"); }
                    if !ssh { failed.push("SSH port 22 not listening"); }
                    if !daemon { failed.push("hg680d port 8080 not listening"); }
                    log(&mut logf, el, &format!("ERROR trial slot {slot} UNHEALTHY after {}s grace: failed=[{}] checks=(carrier={car} ssh={ssh} daemon={daemon}); action=reboot -f for Loader retry/rollback", cfg.fail_grace, failed.join("; ")));
                    let _ = Proc::new("/sbin/reboot").arg("-f").status();
                    thread::sleep(Duration::from_secs(30));
                } else if attempts == 0 && el.as_secs() % 5 == 0 {
                    log(&mut logf, el, &format!("WAIT trial slot {slot} unhealthy so far: carrier={car} ssh={ssh} daemon={daemon}; will abort at {}s", cfg.commit_after + cfg.fail_grace));
                }
            }
        }
        // Post-commit continuous local service supervision. Carrier/Internet
        // loss must not reboot the box, but dead local SSH/hg680d must.
        if committed {
            mon_checks = mon_checks.saturating_add(1);
            if mon_checks % 5 == 0 {
                let ssh = listening(22);
                let daemon = listening6(8080);
                if ssh && daemon {
                    if mon_fail > 0 || mon_warned {
                        log(&mut logf, el, &format!("RECOVERED monitor: local services healthy again (ssh=22 listening={ssh} daemon=8080 listening={daemon})"));
                    }
                    mon_fail = 0; mon_warned = false;
                } else {
                    mon_fail = mon_fail.saturating_add(1);
                    log(&mut logf, el, &format!("WARN monitor: local service unhealthy {mon_fail}/3 (ssh_port22={ssh}, hg680d_port8080={daemon}); will self-reboot after 3 consecutive failures"));
                    mon_warned = true;
                    if mon_fail >= 3 {
                        log(&mut logf, el, "ERROR recovery: local service down for 3 consecutive checks (~30s) -> reboot -f to restore active slot");
                        let _ = Proc::new("/sbin/reboot").arg("-f").status();
                        thread::sleep(Duration::from_secs(10));
                    }
                }
            }
        }
        thread::sleep(Duration::from_secs(cfg.interval.max(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_parse() {
        assert_eq!(parse_current("slot=a\ntrial=0\n"), Some(Current{slot:"a".into(),trial:false}));
        assert_eq!(parse_current("slot=b\ntrial=1\n"), Some(Current{slot:"b".into(),trial:true}));
        assert_eq!(parse_current("slot=x\ntrial=1\n"), None);
        assert_eq!(parse_current("slot=a\n"), None);
    }
}
