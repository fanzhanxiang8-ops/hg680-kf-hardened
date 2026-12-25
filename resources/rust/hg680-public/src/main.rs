//! hg680-public: tiny public read-only HTTP service (std only).
//! Runs as non-root ops on 127.0.0.1:8081 behind Cloudflare Quick Tunnel.
use std::io::{Read,Write};
use std::net::{TcpListener,TcpStream};
use std::thread;
use std::time::{Duration,SystemTime,UNIX_EPOCH};
use std::sync::atomic::{AtomicUsize,Ordering};

const INDEX:&str=include_str!("index.html");
const VERSION:&str="1.0.0";
static ACTIVE:AtomicUsize=AtomicUsize::new(0);
const MAX_CONCURRENT:usize=64;
fn ctype(path:&str)->&'static str { if path=="/healthz"||path=="/api/info" {"application/json; charset=utf-8"} else {"text/html; charset=utf-8"} }
fn handle(mut s:TcpStream){
    let _=s.set_read_timeout(Some(Duration::from_secs(3))); let _=s.set_write_timeout(Some(Duration::from_secs(3)));
    let mut buf=[0u8;8192]; let mut n=0usize;
    loop { match s.read(&mut buf[n..]) { Ok(0)=>break,Ok(k)=>{n+=k; if buf[..n].windows(4).any(|w|w==b"\r\n\r\n")||n>=buf.len(){break;}},Err(_)=>break } }
    if n==0{return;}
    let head=String::from_utf8_lossy(&buf[..n]); let first=head.lines().next().unwrap_or(""); let mut it=first.split_whitespace();
    let method=it.next().unwrap_or(""); let target=it.next().unwrap_or("/"); let path=target.split('?').next().unwrap_or("/");
    if method!="GET" && method!="HEAD" { let _=write_resp(&mut s,"405 Method Not Allowed","application/json; charset=utf-8",b"{\"ok\":false,\"error\":\"method not allowed\"}",method=="HEAD"); return; }
    let now=SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_secs()).unwrap_or(0);
    match path {
        "/"|"/index.html" => { let _=write_resp(&mut s,"200 OK","text/html; charset=utf-8",INDEX.as_bytes(),method=="HEAD"); }
        "/healthz" => { let body=format!("{{\"ok\":true,\"service\":\"hg680-public\",\"version\":\"{VERSION}\",\"time\":{now}}}\n"); let _=write_resp(&mut s,"200 OK","application/json; charset=utf-8",body.as_bytes(),method=="HEAD"); }
        "/api/info" => { let body=format!("{{\"service\":\"hg680-public\",\"version\":\"{VERSION}\",\"runtime\":\"Rust std static musl\",\"role\":\"read-only public demo behind free Serveo HTTPS tunnel\",\"admin_exposed\":false}}\n"); let _=write_resp(&mut s,"200 OK","application/json; charset=utf-8",body.as_bytes(),method=="HEAD"); }
        "/favicon.ico" => { let _=write_resp(&mut s,"204 No Content","image/x-icon",b"",true); }
        _ => { let _=write_resp(&mut s,"404 Not Found","application/json; charset=utf-8",b"{\"ok\":false,\"error\":\"not found\"}\n",method=="HEAD"); }
    }
}
fn write_resp(s:&mut TcpStream,status:&str,ct:&str,body:&[u8],head_only:bool)->std::io::Result<()> {
    let hdr=format!("HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'\r\nConnection: close\r\n\r\n",body.len());
    s.write_all(hdr.as_bytes())?; if !head_only { s.write_all(body)?; } s.flush()
}
fn main(){
    let args:Vec<String>=std::env::args().collect(); let mut bind=String::from("127.0.0.1:8081");
    let mut i=1; while i<args.len(){ if args[i]=="--bind" && i+1<args.len(){bind=args[i+1].clone();i+=1;} i+=1; }
    let listener=match TcpListener::bind(&bind){Ok(l)=>l,Err(e)=>{eprintln!("hg680-public: bind {bind} failed: {e}");std::process::exit(1)}};
    println!("hg680-public {VERSION} listening on {bind} (read-only, non-root)");
    for stream in listener.incoming(){ match stream { Ok(mut s)=>{
        let cur=ACTIVE.load(Ordering::Relaxed);
        if cur>=MAX_CONCURRENT { let _=write_resp(&mut s,"503 Service Unavailable","application/json; charset=utf-8",b"{\"ok\":false,\"error\":\"server busy, connection limit reached\"}\n",false); continue; }
        ACTIVE.fetch_add(1,Ordering::Relaxed);
        thread::spawn(move||{ handle(s); ACTIVE.fetch_sub(1,Ordering::Relaxed); });
    }, Err(_)=>{ thread::sleep(Duration::from_millis(50)); } } }
}
