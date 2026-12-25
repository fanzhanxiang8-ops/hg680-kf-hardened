//! hg680-supervisor: low-memory Rust service supervisor with respawn + graceful shutdown.
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SHUTDOWN_FILE: &str = "/run/hg680-supervisor.shutdown";
extern "C" { fn kill(pid: i32, sig: i32) -> i32; }

struct Spec { name: &'static str, prog: &'static str, args: Vec<&'static str>, log: &'static str, pidfile: &'static str }
struct Svc { spec: Spec, child: Option<Child>, pid: Option<u32>, started: Instant, next_start: Instant, restarts: u32 }

fn log(msg: &str) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    println!("[{secs}] {msg}");
    let _ = std::io::stdout().flush();
}
fn specs() -> Vec<Spec> {
    vec![
        Spec{name:"hg680-health",prog:"/usr/local/bin/hg680-health",args:vec!["--state","/data/.hg680/ab-state","--current","/data/.hg680/current","--watchdog","/dev/watchdog","--interval","2","--commit-after","35","--fail-grace","45"],log:"/var/log/hg680-health-console.log",pidfile:"/run/hg680-health.pid"},
        Spec{name:"hg680-monitor",prog:"/usr/local/bin/hg680-monitor",args:vec!["--interval","60","--data-dir","/data/.hg680"],log:"/var/log/hg680-monitor.log",pidfile:"/run/hg680-monitor.pid"},
        Spec{name:"hg680d",prog:"/usr/local/bin/hg680d",args:vec!["--deviceinfo","/dev/mmcblk0p5","--iface","eth0","--bind","[fd00:680::2]:8080","--interval","15"],log:"/var/log/hg680d.log",pidfile:"/run/hg680d.pid"},
        Spec{name:"hg680-panel",prog:"/usr/local/bin/hg680-panel",args:vec!["--config","/data/.hg680/panel.conf","--bind","127.0.0.1:8080"],log:"/var/log/hg680-panel.log",pidfile:"/run/hg680-panel.pid"},
        Spec{name:"dropbear",prog:"/usr/sbin/dropbear",args:vec!["-R","-s","-T","3","-w","-E","-F","-p","[::]:22","-p","0.0.0.0:22","-P","/run/dropbear.pid"],log:"/var/log/dropbear.log",pidfile:"/run/dropbear.pid"},
    ]
}
fn spawn(svc: &mut Svc) {
    if Instant::now() < svc.next_start { return; }
    let out = OpenOptions::new().create(true).append(true).open(svc.spec.log);
    let mut cmd = Command::new(svc.spec.prog);
    cmd.args(&svc.spec.args).stdin(Stdio::null());
    match out {
        Ok(f) => { match f.try_clone() { Ok(e) => { cmd.stdout(Stdio::from(f)).stderr(Stdio::from(e)); }, Err(_) => {} } }
        Err(_) => {}
    }
    match cmd.spawn() {
        Ok(child) => {
            let pid = child.id();
            if !svc.spec.pidfile.is_empty() { let _ = fs::write(svc.spec.pidfile, format!("{pid}\n")); }
            log(&format!("START {} pid={pid}", svc.spec.name));
            svc.child = Some(child); svc.pid = Some(pid); svc.started = Instant::now();
        }
        Err(e) => { log(&format!("ERROR spawn {}: {e}; retry in 2s", svc.spec.name)); svc.next_start = Instant::now() + Duration::from_secs(2); }
    }
}
fn shutdown(mut services: Vec<Svc>, mode: &str) -> ! {
    log(&format!("SHUTDOWN begin mode={mode}; sending SIGTERM to {} services", services.len()));
    for s in services.iter() { if let Some(pid)=s.pid { unsafe { kill(pid as i32, 15); } } }
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let mut alive = 0;
        for s in services.iter_mut() { if let Some(ch)=s.child.as_mut() { match ch.try_wait() { Ok(Some(st))=>{ log(&format!("STOP {} status={st}", s.spec.name)); s.child=None; }, Ok(None)=>{alive+=1;}, Err(_)=>{} } } }
        if alive == 0 || Instant::now() >= deadline { break; }
        thread::sleep(Duration::from_millis(150));
    }
    for s in services.iter_mut() { if let Some(ch)=s.child.as_mut() { log(&format!("KILL {} (did not exit on SIGTERM)", s.spec.name)); let _=ch.kill(); let _=ch.wait(); } }
    let _=Command::new("/bin/sync").status();
    let bin = if mode == "reboot" { "/sbin/reboot" } else { "/sbin/poweroff" };
    log(&format!("SHUTDOWN sync complete -> {bin} -f"));
    let _=Command::new(bin).arg("-f").status();
    loop { thread::sleep(Duration::from_secs(30)); }
}
fn request_shutdown(mode: &str) -> i32 {
    let mode = if mode == "reboot" || mode == "halt" { mode } else { "poweroff" };
    let sup_alive = fs::read_to_string("/run/hg680-supervisor.pid").ok().and_then(|v|v.trim().parse::<i32>().ok()).map(|p| unsafe { kill(p, 0) } == 0).unwrap_or(false);
    if sup_alive {
        let _=fs::write(SHUTDOWN_FILE, format!("{mode}\n"));
        log(&format!("graceful shutdown requested: mode={mode} (supervisor will stop services, sync, then {mode})"));
        0
    } else {
        let _=Command::new("/bin/sync").status();
        let bin=if mode=="reboot"{"/sbin/reboot"}else{"/sbin/poweroff"}; let _=Command::new(bin).arg("-f").status(); 0
    }
}
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("shutdown") {
        std::process::exit(request_shutdown(args.get(1).map(String::as_str).unwrap_or("poweroff")));
    }
    let _=fs::remove_file(SHUTDOWN_FILE);
    log("hg680-supervisor started");
    let mut services: Vec<Svc> = specs().into_iter().map(|spec|Svc{spec,child:None,pid:None,started:Instant::now(),next_start:Instant::now(),restarts:0}).collect();
    for svc in services.iter_mut() { spawn(svc); }
    loop {
        if let Ok(mode)=fs::read_to_string(SHUTDOWN_FILE) { shutdown(services, mode.trim()); }
        for svc in services.iter_mut() {
            let mut died: Option<String> = None;
            if let Some(ch)=svc.child.as_mut() {
                match ch.try_wait() {
                    Ok(Some(st)) => { died=Some(st.to_string()); }
                    Ok(None) => {}
                    Err(e) => { died=Some(format!("wait error: {e}")); }
                }
            }
            if let Some(st)=died {
                let lived=svc.started.elapsed();
                log(&format!("EXIT {} pid={:?} status={st}; lived={:.1}s -> auto-restart", svc.spec.name, svc.pid, lived.as_secs_f64()));
                svc.child=None; svc.pid=None; svc.restarts+=1;
                svc.next_start=Instant::now()+if lived<Duration::from_secs(2){Duration::from_secs(2)}else{Duration::from_millis(400)};
            }
            if svc.child.is_none() { spawn(svc); }
        }
        thread::sleep(Duration::from_millis(500));
    }
}
