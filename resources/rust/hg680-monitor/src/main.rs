//! hg680-monitor: tiny Rust metrics sampler + threshold alerts (no external crates).
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn read_trim(p:&str)->String { fs::read_to_string(p).unwrap_or_default().trim().to_string() }
fn now()->u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_secs()).unwrap_or(0) }
fn df_pct(path:&str)->u32 {
    let out=Command::new("df").args(["-k",path]).output();
    if let Ok(o)=out { let s=String::from_utf8_lossy(&o.stdout); if let Some(line)=s.lines().nth(1) { let c:Vec<&str>=line.split_whitespace().collect(); if c.len()>=5 { return c[4].trim_end_matches('%').parse().unwrap_or(0); } } }
    0
}
struct AlertState { temp_level:u8, mem_low:bool, disk_high:bool }
fn main() {
    let args:Vec<String>=env::args().skip(1).collect(); let mut interval=60u64; let mut dir=PathBuf::from("/data/.hg680"); let mut i=0;
    while i<args.len(){ match args[i].as_str(){"--interval"=>{interval=args.get(i+1).and_then(|v|v.parse().ok()).unwrap_or(60);i+=1;},"--data-dir"=>{dir=PathBuf::from(args.get(i+1).cloned().unwrap_or_default());i+=1;},"--help"|"-h"=>{println!("hg680-monitor [--interval SECS] [--data-dir DIR]");return;},x=>{eprintln!("unknown arg {x}");std::process::exit(2);}} i+=1; }
    let _=fs::create_dir_all(&dir);
    let metrics=dir.join("metrics.csv"); let alerts=dir.join("alerts.log");
    if !metrics.exists(){ let _=fs::write(&metrics,"epoch,temp_c,mem_available_kb,load1,root_used_pct,data_used_pct\n"); }
    println!("[{}] hg680-monitor started interval={}s dir={}",now(),interval,dir.display());
    let mut st=AlertState{temp_level:0,mem_low:false,disk_high:false};
    loop {
        let t_mc=read_trim("/sys/class/thermal/thermal_zone0/temp").parse::<i32>().unwrap_or(0);
        let temp_c=(t_mc as f64)/1000.0;
        let mut mem_avail=0u64;
        if let Ok(mem)=fs::read_to_string("/proc/meminfo"){ for l in mem.lines(){ if let Some(v)=l.strip_prefix("MemAvailable:"){ mem_avail=v.split_whitespace().next().unwrap_or("0").parse().unwrap_or(0); } } }
        let load1=read_trim("/proc/loadavg").split_whitespace().next().unwrap_or("0").to_string();
        let root_pct=df_pct("/"); let data_pct=df_pct("/data"); let ts=now();
        let line=format!("{ts},{temp_c:.1},{mem_avail},{load1},{root_pct},{data_pct}\n");
        // Append + rotate at 5000 lines (~3.5 days at 60s) to limit eMMC wear and size.
        let rotate=fs::read_to_string(&metrics).map(|s|s.lines().count()>=5000).unwrap_or(false);
        if rotate { let old=dir.join("metrics.1.csv"); let _=fs::remove_file(&old); let _=fs::rename(&metrics,&old); let _=fs::write(&metrics,"epoch,temp_c,mem_available_kb,load1,root_used_pct,data_used_pct\n"); }
        if let Ok(mut f)=OpenOptions::new().create(true).append(true).open(&metrics){ let _=f.write_all(line.as_bytes()); }
        let mut events:Vec<String>=Vec::new();
        let new_level=if t_mc>=85000{2}else if t_mc>=75000{1}else if t_mc<72000{0}else{st.temp_level};
        if new_level!=st.temp_level { events.push(if new_level==2{format!("CRITICAL temperature {temp_c:.1}C >= 85C")}else if new_level==1{format!("WARNING temperature {temp_c:.1}C >= 75C")}else{format!("RECOVERED temperature {temp_c:.1}C < 72C")}); st.temp_level=new_level; }
        let ml=if mem_avail<150_000{true}else if mem_avail>200_000{false}else{st.mem_low};
        if ml!=st.mem_low { events.push(if ml{format!("WARNING available memory {mem_avail} KiB < 150000 KiB")}else{format!("RECOVERED available memory {mem_avail} KiB")}); st.mem_low=ml; }
        let dh=if data_pct>=85{true}else if data_pct<80{false}else{st.disk_high};
        if dh!=st.disk_high { events.push(if dh{format!("WARNING /data usage {data_pct}% >= 85%")}else{format!("RECOVERED /data usage {data_pct}%")}); st.disk_high=dh; }
        if !events.is_empty() { if let Ok(mut f)=OpenOptions::new().create(true).append(true).open(&alerts){ for e in events{ let s=format!("{ts} {e}\n"); let _=f.write_all(s.as_bytes()); println!("[ALERT] {e}"); } } }
        thread::sleep(Duration::from_secs(interval.max(5)));
    }
}
