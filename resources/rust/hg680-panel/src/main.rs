//! hg680-panel: dependency-free Rust HTTP control panel with embedded HTML.
//! PBKDF2-HMAC-SHA256 login, in-memory sessions, HttpOnly/SameSite cookies,
//! CSRF tokens, LAN-only bind, low RSS. No database, no Node/Go runtime.
use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const INDEX: &str = include_str!("index.html");

/* ------------------------- minimal SHA-256 / PBKDF2 ------------------------- */
const K: [u32; 64] = [
    0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
    0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
    0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
    0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
    0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
    0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
    0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
    0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
];
fn sha256(msg: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19];
    let mut data = msg.to_vec();
    let bitlen = (data.len() as u64) * 8;
    data.push(0x80);
    while data.len() % 64 != 56 { data.push(0); }
    data.extend_from_slice(&bitlen.to_be_bytes());
    for chunk in data.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]); }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a,mut b,mut c,mut d,mut e,mut f,mut g,mut hh) = (h[0],h[1],h[2],h[3],h[4],h[5],h[6],h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh=g; g=f; f=e; e=d.wrapping_add(t1); d=c; c=b; b=a; a=t1.wrapping_add(t2);
        }
        for (i,v) in [a,b,c,d,e,f,g,hh].iter().enumerate() { h[i]=h[i].wrapping_add(*v); }
    }
    let mut out=[0u8;32];
    for i in 0..8 { out[i*4..i*4+4].copy_from_slice(&h[i].to_be_bytes()); }
    out
}
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8;32] {
    let mut k = if key.len() > 64 { sha256(key).to_vec() } else { key.to_vec() };
    k.resize(64, 0);
    let mut inner=Vec::with_capacity(64+msg.len());
    let mut outer=Vec::with_capacity(64+32);
    for i in 0..64 { inner.push(k[i]^0x36); outer.push(k[i]^0x5c); }
    inner.extend_from_slice(msg);
    let ih=sha256(&inner);
    outer.extend_from_slice(&ih);
    sha256(&outer)
}
fn pbkdf2(password: &str, salt: &[u8], iters: u32) -> [u8;32] {
    let mut first = salt.to_vec(); first.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password.as_bytes(), &first);
    let mut out = u;
    for _ in 1..iters {
        u = hmac_sha256(password.as_bytes(), &u);
        for i in 0..32 { out[i] ^= u[i]; }
    }
    out
}
fn hex(bytes: &[u8]) -> String { let mut s=String::with_capacity(bytes.len()*2); for b in bytes { s.push_str(&format!("{b:02x}")); } s }
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len()%2!=0 { return None; }
    (0..s.len()/2).map(|i| u8::from_str_radix(&s[i*2..i*2+2],16).ok()).collect()
}
fn random_hex(n: usize) -> String {
    let mut b=vec![0u8;n];
    if let Ok(mut f)=File::open("/dev/urandom") { let _=f.read_exact(&mut b); }
    else { let t=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos(); for i in 0..n { b[i]=((t>>((i%16)*8)) as u8)^(i as u8); } }
    hex(&b)
}

/* --------------------------------- config --------------------------------- */
struct Config { username: String, salt: Vec<u8>, hash: Vec<u8>, iters: u32, bind: String, config_path: PathBuf }
fn load_config(path: &Path, bind: &str) -> Result<Config,String> {
    let text=fs::read_to_string(path).map_err(|e|format!("read {}: {e}",path.display()))?;
    let mut kv=HashMap::new();
    for line in text.lines() { let l=line.trim(); if l.is_empty()||l.starts_with('#'){continue;} if let Some((k,v))=l.split_once('='){kv.insert(k.trim().to_string(),v.trim().to_string());} }
    let username=kv.get("username").cloned().ok_or("panel.conf missing username")?;
    let salt=unhex(kv.get("salt_hex").ok_or("panel.conf missing salt_hex")?).ok_or("bad salt_hex")?;
    let hash=unhex(kv.get("hash_hex").ok_or("panel.conf missing hash_hex")?).ok_or("bad hash_hex")?;
    let iters=kv.get("iterations").and_then(|v|v.parse().ok()).unwrap_or(20000);
    Ok(Config{username,salt,hash,iters,bind:bind.into(),config_path:path.to_path_buf()})
}

/* -------------------------------- HTTP core -------------------------------- */
#[derive(Clone)]
struct Session { csrf:String, expires:Instant }
struct App { cfg: Mutex<Config>, sessions: Mutex<HashMap<String,Session>>, failures: Mutex<HashMap<String,(u32,Instant)>> }
struct Req { method:String, path:String, body:String, cookie:HashMap<String,String>, headers:HashMap<String,String> }
struct RawHead { method:String, target:String, path:String, headers:HashMap<String,String>, cookie:HashMap<String,String>, leftover:Vec<u8> }
fn read_line(bytes:&[u8], start:&mut usize)->String { while *start<bytes.len() && bytes[*start]!=b'\r' && bytes[*start]!=b'\n' {*start+=1;} let s=String::from_utf8_lossy(&bytes[..*start]).to_string(); while *start<bytes.len() && (bytes[*start]==b'\r'||bytes[*start]==b'\n') {*start+=1;} s }
fn read_head(stream:&mut TcpStream)->Option<RawHead> {
    let mut buf=Vec::new(); let mut tmp=[0u8;4096]; let mut header_end=None;
    loop {
        let n=stream.read(&mut tmp).ok()?; if n==0 { if buf.is_empty(){return None;} else {break;} }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p)=buf.windows(4).position(|w|w==b"\r\n\r\n") { header_end=Some(p+4); break; }
        if buf.len()>32768 { return None; }
    }
    let he=header_end.unwrap_or(buf.len());
    let head=String::from_utf8_lossy(&buf[..he]).to_string();
    let mut lines=head.split("\r\n"); let first=lines.next()?; let mut fl=first.split_whitespace();
    let method=fl.next()?.to_string(); let target=fl.next()?.to_string();
    let path=target.split('?').next().unwrap_or("/").to_string();
    let mut headers=HashMap::new(); let mut cookie=HashMap::new();
    for l in lines { if let Some((k,v))=l.split_once(':') { let k=k.trim().to_ascii_lowercase(); let v=v.trim().to_string(); if k=="cookie" { for part in v.split(';') { if let Some((ck,cv))=part.trim().split_once('=') {cookie.insert(ck.trim().to_string(),cv.trim().to_string());} } } headers.insert(k,v); } }
    Some(RawHead{method,target:target.clone(),path,headers,cookie,leftover:buf.get(he..).unwrap_or(&[]).to_vec()})
}
fn read_small_body(stream:&mut TcpStream, headers:&HashMap<String,String>, mut body:Vec<u8>, max:usize)->String {
    let len=headers.get("content-length").and_then(|v|v.parse::<usize>().ok()).unwrap_or(0).min(max);
    let mut tmp=[0u8;4096];
    while body.len()<len { match stream.read(&mut tmp){Ok(0)=>break,Ok(n)=>body.extend_from_slice(&tmp[..n]),Err(_)=>break} }
    body.truncate(len); String::from_utf8_lossy(&body).to_string()
}
fn query_map(query:&str)->HashMap<String,String> {
    let mut m=HashMap::new(); for p in query.split('&'){ if let Some((k,v))=p.split_once('='){ m.insert(k.to_string(),v.to_string()); } } m
}
fn respond(stream:&mut TcpStream,status:&str,ctype:&str,extra:&str,body:&str) {
    let hdr=format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n{extra}\r\n",body.as_bytes().len());
    let _=stream.write_all(hdr.as_bytes()); let _=stream.write_all(body.as_bytes()); let _=stream.flush();
}
fn json_str(s:&str)->String { let mut o=String::with_capacity(s.len()+2); o.push('"'); for c in s.chars(){match c{'"'=>o.push_str("\\\""),'\\'=>o.push_str("\\\\"),'\n'=>o.push_str("\\n"),'\r'=>o.push_str("\\r"),'\t'=>o.push_str("\\t"),c if (c as u32)<32=>o.push_str(&format!("\\u{:04x}",c as u32)),c=>o.push(c)}} o.push('"'); o }
fn json_field<'a>(body:&'a str,key:&str)->Option<String> {
    let needle=format!("\"{key}\""); let pos=body.find(&needle)?; let rest=&body[pos+needle.len()..]; let colon=rest.find(':')?; let val=rest[colon+1..].trim_start();
    if let Some(stripped)=val.strip_prefix('"') { let mut out=String::new(); let mut esc=false; for c in stripped.chars(){ if esc {out.push(match c{'n'=>'\n','r'=>'\r','t'=>'\t',x=>x}); esc=false;} else if c=='\\'{esc=true;} else if c=='"'{break;} else {out.push(c);} } Some(out) } else { Some(val.chars().take_while(|c|*c!=','&&*c!='}').collect::<String>().trim().to_string()) }
}
fn status(status:&str,msg:&str)->String { format!("{{\"ok\":{},\"message\":{}}}",if status=="200 OK"{"true"}else{"false"},json_str(msg)) }

fn authed(app:&Arc<App>,req:&Req)->Option<(String,Session)> {
    let sid=req.cookie.get("hg680sid")?.clone();
    let mut map=app.sessions.lock().ok()?; let s=map.get(&sid)?.clone();
    if s.expires<Instant::now(){map.remove(&sid);return None;}
    Some((sid,s))
}

/* ------------------------------ system probes ------------------------------ */
fn read_trim(p:&str)->String { fs::read_to_string(p).unwrap_or_default().trim().to_string() }
fn cmd(prog:&str,args:&[&str])->String { match Command::new(prog).args(args).output(){Ok(o)=>String::from_utf8_lossy(&if o.status.success(){&o.stdout}else{&o.stderr}).to_string(),Err(e)=>format!("exec {prog}: {e}")} }
fn tail_path(path:&str,n:usize)->String { let t=fs::read_to_string(path).unwrap_or_default(); let lines:Vec<&str>=t.lines().collect(); lines[lines.len().saturating_sub(n)..].join("\n") }
fn proc_rss(pid:u32)->Option<u64> { let t=fs::read_to_string(format!("/proc/{pid}/status")).ok()?; for l in t.lines(){ if let Some(v)=l.strip_prefix("VmRSS:"){return v.split_whitespace().next()?.parse().ok();}} None }
fn service(name:&str,pidfile:&str,needle:&str)->String {
    let mut pid=read_trim(pidfile).parse::<u32>().ok();
    if pid.is_none() && !needle.is_empty() { if let Ok(rd)=fs::read_dir("/proc"){ for e in rd.flatten(){ if let Some(p)=e.file_name().to_str().and_then(|s|s.parse::<u32>().ok()){ let c=fs::read(format!("/proc/{p}/cmdline")).unwrap_or_default(); if String::from_utf8_lossy(&c).contains(needle){pid=Some(p);break;} } } } }
    let running=pid.is_some(); let rss=pid.and_then(proc_rss).unwrap_or(0);
    format!("{{\"name\":{},\"running\":{},\"pid\":{},\"rss_kb\":{rss}}}",json_str(name),running,pid.map(|p|p.to_string()).unwrap_or("null".into()))
}
fn collect_status()->String {
    let up_sec=read_trim("/proc/uptime").split_whitespace().next().and_then(|v|v.parse::<f64>().ok()).unwrap_or(0.0);
    let load=read_trim("/proc/loadavg");
    let mut lv=load.split_whitespace(); let l1=lv.next().unwrap_or("0"); let l5=lv.next().unwrap_or("0"); let l15=lv.next().unwrap_or("0");
    let mem=fs::read_to_string("/proc/meminfo").unwrap_or_default(); let mut kv=HashMap::new(); for l in mem.lines(){if let Some((k,v))=l.split_once(':'){kv.insert(k.trim(),v.trim().split_whitespace().next().unwrap_or("0").to_string());}}
    let mt=kv.get("MemTotal").and_then(|v|v.parse::<u64>().ok()).unwrap_or(0); let ma=kv.get("MemAvailable").and_then(|v|v.parse::<u64>().ok()).unwrap_or(0); let mu=mt.saturating_sub(ma);
    let temp=read_trim("/sys/class/thermal/thermal_zone0/temp");
    let st=fs::read_to_string("/data/.hg680/ab-state").unwrap_or_default(); let mut ab=HashMap::new(); for l in st.lines(){if let Some((k,v))=l.split_once('='){ab.insert(k.trim().to_string(),v.trim().to_string());}}
    let cur=fs::read_to_string("/data/.hg680/current").unwrap_or_default();
    let mut svc=Vec::new(); svc.push(service("hg680-panel","/run/hg680-panel.pid","hg680-panel")); svc.push(service("hg680d","/run/hg680d.pid","hg680d")); svc.push(service("hg680-health","/run/hg680-health.pid","hg680-health")); svc.push(service("hg680-monitor","/run/hg680-monitor.pid","hg680-monitor")); svc.push(service("dropbear","/run/dropbear.pid","dropbear")); svc.push(service("ntpd","", "ntpd")); svc.push(service("udhcpc","/run/udhcpc.eth0.pid","udhcpc -i")); svc.push(service("udhcpc6","/run/udhcpc6.eth0.pid","udhcpc6 -i"));
    let firewall=cmd("/usr/sbin/nft",&["list","table","inet","hg680"]); let fw_ok=firewall.contains("policy drop");
    let mut bundles=Vec::new(); if let Ok(rd)=fs::read_dir("/data"){ for e in rd.flatten(){ if let Some(n)=e.file_name().to_str(){ if n.starts_with("ota_") && e.path().is_dir() && e.path().join("manifest").is_file(){ let m=fs::read_to_string(e.path().join("manifest")).unwrap_or_default(); let ver=m.lines().find_map(|l|l.strip_prefix("version=")).unwrap_or("?").trim().to_string(); bundles.push(format!("{{\"name\":{},\"version\":{}}}",json_str(n),json_str(&ver))); } } } }
    let health_tail=tail_path("/var/log/hg680-health.log",6);
    let df=cmd("df",&["-k","/","/data"]); let mut disks=Vec::new();
    for l in df.lines().skip(1) { let c:Vec<&str>=l.split_whitespace().collect(); if c.len()>=6 { let total=c[1].parse::<u64>().unwrap_or(0); let used=c[2].parse::<u64>().unwrap_or(0); let avail=c[3].parse::<u64>().unwrap_or(0); disks.push(format!("{{\"fs\":{},\"total_kb\":{total},\"used_kb\":{used},\"avail_kb\":{avail},\"pct\":\"{}\",\"mount\":{}}}",json_str(c[0]),c[4],json_str(c[5]))); } }
    let date=cmd("date",&["-u","+%Y-%m-%d %H:%M:%S UTC"]);
    let ip4=read_trim("/sys/class/net/eth0/operstate");
    format!("{{\
\"ok\":true,\"hostname\":{},\"kernel\":{},\"release\":{},\"date\":{},\"uptime_s\":{:.0},\"load\":[{},{},{}],\
\"mem\":{{\"total_kb\":{mt},\"available_kb\":{ma},\"used_kb\":{mu}}},\"temp_c\":{},\
\"ab\":{{\"active\":{},\"trial\":{},\"tries\":{},\"max_tries\":{},\"good_a\":{},\"good_b\":{},\"version_a\":{},\"version_b\":{}}},\
\"current\":{},\"watchdog\":{{\"state\":{},\"timeout\":{}}},\
\"services\":[{}],\"firewall\":{{\"loaded\":{},\"policy\":{}}},\
\"net\":{{\"eth0\":{},\"ipv4\":{},\"ipv6\":{}}},\"disks\":[{}],\"bundles\":[{}],\"health_tail\":{}}}",
        json_str(&read_trim("/proc/sys/kernel/hostname")),json_str(&read_trim("/proc/sys/kernel/osrelease")),json_str(&read_trim("/etc/hg680-release")),json_str(&date.trim()),up_sec,l1,l5,l15,
        if temp.is_empty(){"null".into()}else{format!("{:.1}",temp.parse::<f64>().unwrap_or(0.0)/1000.0)},
        json_str(ab.get("active").map(String::as_str).unwrap_or("?")),json_str(ab.get("trial").map(String::as_str).unwrap_or("")),ab.get("tries").map(String::as_str).unwrap_or("0"),ab.get("max_tries").map(String::as_str).unwrap_or("3"),
        ab.get("good_a").map(|v|v=="1").unwrap_or(false),ab.get("good_b").map(|v|v=="1").unwrap_or(false),json_str(ab.get("version_a").map(String::as_str).unwrap_or("")),json_str(ab.get("version_b").map(String::as_str).unwrap_or("")),
        json_str(&cur.replace('\n'," ")),
        json_str(&read_trim("/sys/class/watchdog/watchdog0/state")),json_str(&read_trim("/sys/class/watchdog/watchdog0/timeout")),
        svc.join(","),fw_ok,if fw_ok{json_str("drop")}else{json_str("not-loaded")},
        json_str(&ip4),
        json_str(cmd("ip",&["-4","-br","addr","show","eth0"]).trim()),json_str(cmd("ip",&["-6","-br","addr","show","eth0"]).trim()),
        disks.join(","),bundles.join(","),json_str(&health_tail)
    )
    .replace("\\\n","")
}

/* -------------------------------- handlers -------------------------------- */
fn handle_upload(mut stream:TcpStream, app:Arc<App>, raw:RawHead) {
    let dummy=Req{method:raw.method.clone(),path:raw.path.clone(),body:String::new(),cookie:raw.cookie.clone(),headers:raw.headers.clone()};
    let Some((_,sess))=authed(&app,&dummy) else { respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录")); return; };
    if raw.headers.get("x-csrf-token")!=Some(&sess.csrf) { respond(&mut stream,"403 Forbidden","application/json","",&status("403 Forbidden","CSRF token 无效")); return; }
    let q=query_map(raw.target.split_once('?').map(|x|x.1).unwrap_or(""));
    let bundle=q.get("bundle").cloned().unwrap_or_default(); let file=q.get("file").cloned().unwrap_or_default();
    if !bundle.starts_with("ota_") || bundle.len()>64 || !bundle.chars().all(|c|c.is_ascii_alphanumeric()||c=='_'||c=='-'||c=='.') { respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request","非法 bundle 名称（需 ota_ 前缀，仅字母数字 _ - .）")); return; }
    if !matches!(file.as_str(),"manifest"|"Image"|"dtb"|"rootfs.ext4") { respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request","非法文件名（只允许 manifest/Image/dtb/rootfs.ext4）")); return; }
    let len=match raw.headers.get("content-length").and_then(|v|v.parse::<usize>().ok()) { Some(n) if n>0 && n<=512*1024*1024 => n, _ => { respond(&mut stream,"413 Payload Too Large","application/json","",&status("413 Payload Too Large","缺少或非法 Content-Length（允许1字节~512MiB）")); return; } };
    let dir=PathBuf::from("/data").join(&bundle);
    if let Err(e)=fs::create_dir_all(&dir) { respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("创建目录失败: {e}"))); return; }
    let tmp=dir.join(format!(".{file}.upload")); let final_path=dir.join(&file);
    let mut out=match File::create(&tmp){Ok(f)=>f,Err(e)=>{respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("创建临时文件失败: {e}")));return;}};
    let mut written=0usize;
    let take=raw.leftover.len().min(len);
    if take>0 { if let Err(e)=out.write_all(&raw.leftover[..take]) { let _=fs::remove_file(&tmp); respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("写入失败: {e}"))); return; } written+=take; }
    let mut buf=[0u8;65536];
    while written<len {
        let want=(len-written).min(buf.len());
        match stream.read(&mut buf[..want]) {
            Ok(0)=>break, Err(e)=>{ let _=fs::remove_file(&tmp); respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request",&format!("读取上传流失败: {e}"))); return; },
            Ok(n)=>{ if let Err(e)=out.write_all(&buf[..n]) { let _=fs::remove_file(&tmp); respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("写盘失败: {e}"))); return; } written+=n; }
        }
    }
    if written!=len { let _=fs::remove_file(&tmp); respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request",&format!("上传不完整: 收到 {written}/{len} 字节"))); return; }
    if let Err(e)=out.sync_all() { let _=fs::remove_file(&tmp); respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("fsync失败: {e}"))); return; }
    drop(out);
    if let Err(e)=fs::rename(&tmp,&final_path) { let _=fs::remove_file(&tmp); respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("rename失败: {e}"))); return; }
    respond(&mut stream,"200 OK","application/json","",&format!("{{\"ok\":true,\"message\":{}}}",json_str(&format!("uploaded {bundle}/{file} {written} bytes"))));
}

fn handle(mut stream:TcpStream,app:Arc<App>) {
    let _=stream.set_read_timeout(Some(Duration::from_secs(8))); let _=stream.set_write_timeout(Some(Duration::from_secs(8)));
    // Uploads can be hundreds of MiB: use a longer read timeout and stream directly to disk.
    let Some(raw)=read_head(&mut stream) else { return; };
    if raw.method=="POST" && raw.path=="/api/ota/upload" {
        let _=stream.set_read_timeout(Some(Duration::from_secs(300)));
        handle_upload(stream,app,raw);
        return;
    }
    let RawHead{method,path,headers,cookie,leftover,target:_}=raw;
    let body=read_small_body(&mut stream,&headers,leftover,2_000_000);
    let req=Req{method,path,body,cookie,headers};
    let remote=stream.peer_addr().map(|a|a.ip().to_string()).unwrap_or_default();
    match (req.method.as_str(),req.path.as_str()) {
        ("GET","/")|("GET","/index.html") => respond(&mut stream,"200 OK","text/html; charset=utf-8","",&INDEX),
        ("POST","/api/login") => {
            let now=Instant::now();
            { let mut f=app.failures.lock().unwrap(); if let Some((n,until))=f.get(&remote){ if *n>=5 && *until>now { respond(&mut stream,"429 Too Many Requests","application/json","",&status("429 Too Many Requests","登录失败次数过多，请稍后再试")); return; } } }
            let u=json_field(&req.body,"username").unwrap_or_default(); let p=json_field(&req.body,"password").unwrap_or_default();
            let (ok, uname, iters) = { let cfg=app.cfg.lock().unwrap(); let ok_u=u==cfg.username; let got=pbkdf2(&p,&cfg.salt,cfg.iters); let mut diff=0u8; for i in 0..got.len().min(cfg.hash.len()){diff|=got[i]^cfg.hash[i];} (ok_u && cfg.hash.len()==32 && diff==0, cfg.username.clone(), cfg.iters) };
            let _ = iters;
            if ok {
                app.failures.lock().unwrap().remove(&remote);
                let sid=random_hex(24); let csrf=random_hex(24); let mut map=app.sessions.lock().unwrap(); map.retain(|_,s|s.expires>now); map.insert(sid.clone(),Session{csrf:csrf.clone(),expires:now+Duration::from_secs(12*3600)});
                respond(&mut stream,"200 OK","application/json",&format!("Set-Cookie: hg680sid={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200\r\n"),&format!("{{\"ok\":true,\"csrf\":{},\"username\":{}}}",json_str(&csrf),json_str(&uname)));
            } else {
                let mut f=app.failures.lock().unwrap(); let e=f.entry(remote.clone()).or_insert((0,now)); if e.1<=now {e.0=0;} e.0+=1; e.1=now+Duration::from_secs(300);
                respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","用户名或密码错误"));
            }
        }
        ("POST","/api/logout") => { if let Some((sid,_))=authed(&app,&req){app.sessions.lock().unwrap().remove(&sid);} respond(&mut stream,"200 OK","application/json","Set-Cookie: hg680sid=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0\r\n","{\"ok\":true}"); }
        ("GET","/api/status") => { if authed(&app,&req).is_none(){respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录或会话过期"));return;} respond(&mut stream,"200 OK","application/json","",&collect_status()); }
        ("GET","/api/logs") => {
            if authed(&app,&req).is_none(){respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录"));return;}
            let q=req.path;
            let _=q;
            // query string is after ?; read_req strips it, so parse from raw header unavailable; accept name via POST body instead below.
            respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request","use POST /api/logs"));
        }
        ("POST","/api/logs") => {
            if authed(&app,&req).is_none(){respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录"));return;}
            let name=json_field(&req.body,"name").unwrap_or_default();
            let (path_or_cmd,is_cmd)=match name.as_str(){"health"=>("/var/log/hg680-health.log",false),"loader"=>("/data/.hg680/loader-last.log",false),"nft"=>("/var/log/nftables-load.log",false),"ntpd"=>("/var/log/ntpd.log",false),"hg680d"=>("/var/log/hg680d.log",false),"udhcpc"=>("/var/log/udhcpc.log",false),"udhcpc6"=>("/var/log/udhcpc6.log",false),"dhcp-launcher"=>("/var/log/net-dhcp-launcher.log",false),"alerts"=>("/data/.hg680/alerts.log",false),"metrics"=>("/data/.hg680/metrics.csv",false),"supervisor"=>("/var/log/hg680-supervisor.log",false),"monitor"=>("/var/log/hg680-monitor.log",false),"panel"=>("/var/log/hg680-panel.log",false),"dropbear"=>("/var/log/dropbear.log",false),"dmesg"=>("",true),_=>("",false)};
            let text=if is_cmd { let d=cmd("dmesg",&[]); let l:Vec<&str>=d.lines().collect(); l[l.len().saturating_sub(80)..].join("\n") } else if path_or_cmd.is_empty(){String::new()} else {tail_path(path_or_cmd,80)};
            respond(&mut stream,"200 OK","application/json","",&format!("{{\"ok\":true,\"name\":{},\"text\":{}}}",json_str(&name),json_str(&text)));
        }
        ("POST","/api/action") => {
            let Some((_,sess))=authed(&app,&req) else {respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录"));return;};
            if req.headers.get("x-csrf-token")!=Some(&sess.csrf){respond(&mut stream,"403 Forbidden","application/json","",&status("403 Forbidden","CSRF token 无效"));return;}
            let action=json_field(&req.body,"action").unwrap_or_default();
            match action.as_str() {
                "reload_firewall" => { let out=cmd("/usr/sbin/nft",&["-f","/etc/nftables.nft"]); respond(&mut stream,"200 OK","application/json","",&format!("{{\"ok\":true,\"message\":{}}}",json_str(if out.trim().is_empty(){"firewall reloaded OK"}else{&out}))); }
                "backup" => { let out=cmd("/usr/local/bin/hg680-backup",&[]); let ok=out.starts_with("OK"); respond(&mut stream,"200 OK","application/json","",&format!("{{\"ok\":{ok},\"message\":{}}}",json_str(out.trim()))); }
                "reboot" => { respond(&mut stream,"200 OK","application/json","",&status("200 OK","系统将在2秒后优雅重启（停止服务→sync→reboot）")); thread::spawn(||{thread::sleep(Duration::from_secs(2));let r=Command::new("/usr/local/bin/hg680-supervisor").args(["shutdown","reboot"]).status(); if r.map(|s|!s.success()).unwrap_or(true){let _=Command::new("/sbin/reboot").arg("-f").status();}}); }
                _ => respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request","未知操作")),
            }
        }
        ("POST","/api/ota/stage") => {
            let Some((_,sess))=authed(&app,&req) else {respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录"));return;};
            if req.headers.get("x-csrf-token")!=Some(&sess.csrf){respond(&mut stream,"403 Forbidden","application/json","",&status("403 Forbidden","CSRF token 无效"));return;}
            let name=json_field(&req.body,"bundle").unwrap_or_default();
            if !name.starts_with("ota_") || !name.chars().all(|c|c.is_ascii_alphanumeric()||c=='_'||c=='-'||c=='.') { respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request","非法 bundle 名称")); return; }
            let dir=format!("/data/{name}"); if !Path::new(&dir).join("manifest").is_file(){respond(&mut stream,"404 Not Found","application/json","",&status("404 Not Found","bundle 不存在或缺 manifest"));return;}
            let out=Command::new("/usr/local/bin/hg680-ota").args(["stage","--bundle",&dir,"--state","/data/.hg680/ab-state","--ab-root","/data/ab","--rootfs-a","/dev/mmcblk0p18","--rootfs-b","/dev/mmcblk0p21"]).output();
            let (ok,msg)=match out{Ok(o)=> (o.status.success(),format!("{}{}",String::from_utf8_lossy(&o.stdout),String::from_utf8_lossy(&o.stderr))),Err(e)=>(false,format!("exec hg680-ota failed: {e}"))};
            respond(&mut stream,"200 OK","application/json","",&format!("{{\"ok\":{ok},\"message\":{}}}",json_str(&msg)));
        }
        ("POST","/api/password") => {
            let Some((_,sess))=authed(&app,&req) else {respond(&mut stream,"401 Unauthorized","application/json","",&status("401 Unauthorized","未登录"));return;};
            if req.headers.get("x-csrf-token")!=Some(&sess.csrf){respond(&mut stream,"403 Forbidden","application/json","",&status("403 Forbidden","CSRF token 无效"));return;}
            let cur=json_field(&req.body,"current").unwrap_or_default(); let new=json_field(&req.body,"new").unwrap_or_default();
            if new.len()<12 { respond(&mut stream,"400 Bad Request","application/json","",&status("400 Bad Request","新密码至少12位")); return; }
            let mut cfg=app.cfg.lock().unwrap();
            let got=pbkdf2(&cur,&cfg.salt,cfg.iters); let mut diff=0u8; for i in 0..got.len().min(cfg.hash.len()){diff|=got[i]^cfg.hash[i];}
            if cfg.hash.len()!=32 || diff!=0 { respond(&mut stream,"403 Forbidden","application/json","",&status("403 Forbidden","当前密码错误")); return; }
            let salt=unhex(&random_hex(16)).unwrap(); let hash=pbkdf2(&new,&salt,cfg.iters);
            let text=format!("username={}\nsalt_hex={}\nhash_hex={}\niterations={}\n",cfg.username,hex(&salt),hex(&hash),cfg.iters);
            let tmp=cfg.config_path.with_extension("conf.new");
            let write_res=(||->std::io::Result<()>{ fs::write(&tmp,text)?; #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; fs::set_permissions(&tmp,fs::Permissions::from_mode(0o600))?; } fs::rename(&tmp,&cfg.config_path)?; Ok(()) })();
            match write_res { Ok(_)=>{ cfg.salt=salt; cfg.hash=hash.to_vec(); drop(cfg); app.sessions.lock().unwrap().clear(); respond(&mut stream,"200 OK","application/json","",&status("200 OK","密码已修改，所有会话已失效，请用新密码重新登录")); }, Err(e)=>{ respond(&mut stream,"500 Internal Server Error","application/json","",&status("500 Internal Server Error",&format!("保存密码失败: {e}"))); } }
        }
        _ => respond(&mut stream,"404 Not Found","application/json","",&status("404 Not Found","not found")),
    }
}

fn main() {
    let args:Vec<String>=env::args().skip(1).collect(); let mut config=PathBuf::from("/data/.hg680/panel.conf"); let mut bind="0.0.0.0:8080".to_string();
    let mut i=0; while i<args.len(){match args[i].as_str(){"--config"=>{config=PathBuf::from(args.get(i+1).cloned().unwrap_or_default());i+=1;},"--bind"=>{bind=args.get(i+1).cloned().unwrap_or_default();i+=1;},"--help"|"-h"=>{println!("hg680-panel --config FILE [--bind ADDR:PORT]");return;},x=>{eprintln!("unknown arg {x}");std::process::exit(2);}} i+=1;}
    let cfg=match load_config(&config,&bind){Ok(c)=>c,Err(e)=>{eprintln!("hg680-panel: {e}");std::process::exit(1);}};
    let bind_addr=cfg.bind.clone(); let cfg_path=cfg.config_path.clone();
    let app=Arc::new(App{cfg:Mutex::new(cfg),sessions:Mutex::new(HashMap::new()),failures:Mutex::new(HashMap::new())});
    let listener=match TcpListener::bind(&bind_addr){Ok(l)=>l,Err(e)=>{eprintln!("hg680-panel: bind {} failed: {e}",bind_addr);std::process::exit(1);}};
    eprintln!("hg680-panel: listening on {} config={}",bind_addr,cfg_path.display());
    for s in listener.incoming(){ if let Ok(s)=s { let a=app.clone(); thread::spawn(move||handle(s,a)); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn sha_vectors() {
        assert_eq!(hex(&sha256(b"abc")),"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"")),"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
    #[test] fn pbkdf2_vector() {
        let h=pbkdf2("password",b"salt",1); assert_eq!(hex(&h),"120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b");
        let h2=pbkdf2("password",b"salt",2); assert_eq!(hex(&h2),"ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43");
    }
    #[test] fn json_parse() { assert_eq!(json_field("{\"username\":\"admin\",\"password\":\"a\\\"b\"}","username"),Some("admin".into())); assert_eq!(json_field("{\"username\":\"admin\",\"password\":\"a\\\"b\"}","password"),Some("a\"b".into())); }
}
