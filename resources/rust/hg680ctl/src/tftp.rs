//! Minimal dependency-free TFTP server for the HG680-KF U-Boot workflow.
//!
//! Supports:
//!   WRQ (U-Boot `tftpput`): receive uploads into --root as <name>, written
//!       first as <name>.partial and atomically renamed after the last block.
//!   RRQ (U-Boot `tftp`): serve downloads from --read-root, lock-step with
//!       blksize and tsize options (U-Boot default windowsize 1 is fine).
//! IPv4 only, one transfer at a time, exact peer matching, safe basenames.
//! Log format intentionally similar to the Python `tftpsrv.py`.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const OP_RRQ: u16 = 1;
const OP_WRQ: u16 = 2;
const OP_DATA: u16 = 3;
const OP_ACK: u16 = 4;
const OP_ERROR: u16 = 5;
const OP_OACK: u16 = 6;
const MAX_BLKSIZE: usize = 65464;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn ts() -> String {
    let s = now_secs() % 86400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

fn log(msg: &str) {
    println!("{} {}", ts(), msg);
}

fn safe_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'_' || *c == b'-')
}

#[derive(Debug, Clone, Copy)]
struct Allow {
    net: u32,
    mask: u32,
}

impl Allow {
    fn parse(s: &str) -> Result<Self, String> {
        let (ip_s, prefix) = match s.split_once('/') {
            Some((a, b)) => {
                let p: u32 = b.parse().map_err(|_| format!("bad prefix in {s}"))?;
                if p > 32 {
                    return Err(format!("bad prefix in {s}"));
                }
                (a, p)
            }
            None => (s, 32),
        };
        let ip: Ipv4Addr = ip_s.parse().map_err(|_| format!("bad IPv4 address {s}"))?;
        let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
        let net = u32::from(ip) & mask;
        Ok(Self { net, mask })
    }
    fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => (u32::from(v4) & self.mask) == self.net,
            IpAddr::V6(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
struct Request {
    name: String,
    mode: String,
    blksize: usize,
    tsize: Option<u64>,
    has_options: bool,
}

fn parse_request(payload: &[u8]) -> Option<Request> {
    let mut fields = payload.split(|b| *b == 0);
    let name = std::str::from_utf8(fields.next()?).ok()?.to_string();
    let mode = std::str::from_utf8(fields.next()?).ok()?.to_ascii_lowercase();
    let mut blksize = 512usize;
    let mut tsize = None;
    let mut has_options = false;
    loop {
        let Some(k) = fields.next() else { break };
        if k.is_empty() {
            break;
        }
        let v = fields.next()?;
        let key = std::str::from_utf8(k).ok()?.to_ascii_lowercase();
        let val = std::str::from_utf8(v).ok()?;
        has_options = true;
        match key.as_str() {
            "blksize" => {
                if let Ok(n) = val.parse::<usize>() {
                    blksize = n.clamp(8, MAX_BLKSIZE);
                }
            }
            "tsize" => tsize = val.parse().ok(),
            _ => {}
        }
    }
    Some(Request { name, mode, blksize, tsize, has_options })
}

fn ack(sock: &UdpSocket, peer: SocketAddr, block: u16) -> std::io::Result<usize> {
    sock.send_to(&[0, OP_ACK as u8, (block >> 8) as u8, block as u8], peer)
}

fn send_error(sock: &UdpSocket, peer: SocketAddr, code: u16, msg: &str) {
    let mut p = Vec::with_capacity(5 + msg.len());
    p.extend_from_slice(&OP_ERROR.to_be_bytes());
    p.extend_from_slice(&code.to_be_bytes());
    p.extend_from_slice(msg.as_bytes());
    p.push(0);
    let _ = sock.send_to(&p, peer);
}

/// Receive one WRQ upload. Returns when final ACK was sent or transfer failed.
fn recv_upload(sock: &UdpSocket, root: &Path, peer: SocketAddr, req: &Request) -> std::io::Result<()> {
    let final_path = root.join(&req.name);
    let partial = root.join(format!("{}.partial", req.name));
    let mut file = File::create(&partial)?;
    let t0 = Instant::now();
    let mut recv_buf = vec![0u8; MAX_BLKSIZE + 16];
    if req.has_options {
        let mut o = Vec::new();
        o.extend_from_slice(&OP_OACK.to_be_bytes());
        o.extend_from_slice(format!("blksize\0{}\0", req.blksize).as_bytes());
        sock.send_to(&o, peer)?;
    } else {
        ack(sock, peer, 0)?;
    }
    log(&format!("WRQ {} from {} blksize={}", req.name, peer.ip(), req.blksize));
    let mut expected: u16 = 1;
    let mut total: u64 = 0;
    loop {
        let (n, from) = match sock.recv_from(&mut recv_buf) {
            Ok(x) => x,
            Err(e) => {
                let _ = file.flush();
                let _ = fs::remove_file(&partial);
                return Err(e);
            }
        };
        if from != peer || n < 4 {
            continue;
        }
        let op = u16::from_be_bytes([recv_buf[0], recv_buf[1]]);
        match op {
            OP_DATA => {
                let block = u16::from_be_bytes([recv_buf[2], recv_buf[3]]);
                let payload = &recv_buf[4..n];
                if block == expected {
                    file.write_all(payload)?;
                    total += payload.len() as u64;
                    ack(sock, peer, block)?;
                    if payload.len() < req.blksize {
                        break;
                    }
                    expected = expected.wrapping_add(1);
                } else if block == expected.wrapping_sub(1) {
                    ack(sock, peer, block)?; // duplicate of last block
                }
            }
            OP_ERROR => {
                let _ = file.flush();
                let _ = fs::remove_file(&partial);
                log(&format!("!! client error on {}: {:?}", req.name, &recv_buf[4..n]));
                return Ok(());
            }
            _ => {}
        }
    }
    file.flush()?;
    drop(file);
    let mut renamed = false;
    for _ in 0..100 {
        match fs::rename(&partial, &final_path) {
            Ok(()) => {
                renamed = true;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    }
    if !renamed {
        // Fallback: copy then remove partial.
        fs::copy(&partial, &final_path)?;
        let _ = fs::remove_file(&partial);
    }
    let dt = t0.elapsed().as_secs_f64();
    log(&format!(
        "DONE {:<28} {:>11} bytes in {:6.1}s ({:.2} MB/s)",
        req.name,
        total,
        dt,
        if dt > 0.0 { total as f64 / dt / 1e6 } else { 0.0 }
    ));
    Ok(())
}

/// Serve one RRQ download, lock-step with retransmission on timeout.
fn send_download(sock: &UdpSocket, read_root: &Path, peer: SocketAddr, req: &Request) -> std::io::Result<()> {
    let path = read_root.join(&req.name);
    let mut file = File::open(&path)?;
    let size = file.metadata()?.len();
    let t0 = Instant::now();
    let mut oack = Vec::new();
    oack.extend_from_slice(&OP_OACK.to_be_bytes());
    oack.extend_from_slice(format!("blksize\0{}\0", req.blksize).as_bytes());
    if req.tsize.is_some() {
        oack.extend_from_slice(format!("tsize\0{}\0", size).as_bytes());
    }
    sock.send_to(&oack, peer)?;
    log(&format!("RRQ {} from {}: {} bytes blksize={}", req.name, peer.ip(), size, req.blksize));
    let mut buf = vec![0u8; 2048];
    // Wait for ACK 0 of the OACK.
    let mut tries = 0;
    loop {
        match sock.recv_from(&mut buf) {
            Ok((n, from)) if from == peer && n >= 4 => {
                let op = u16::from_be_bytes([buf[0], buf[1]]);
                let block = u16::from_be_bytes([buf[2], buf[3]]);
                if op == OP_ACK && block == 0 {
                    break;
                }
                if op == OP_ERROR {
                    log(&format!("!! client error on {}: {:?}", req.name, &buf[4..n]));
                    return Ok(());
                }
            }
            Ok(_) => continue,
            Err(_) => {
                tries += 1;
                if tries > 8 {
                    log(&format!("!! timeout waiting ACK0 for {}", req.name));
                    return Ok(());
                }
                sock.send_to(&oack, peer)?;
            }
        }
    }
    let mut block: u16 = 1;
    let mut off: u64 = 0;
    let mut payload = vec![0u8; req.blksize];
    loop {
        file.seek(SeekFrom::Start(off))?;
        let n = file.read(&mut payload)?;
        let mut pkt = Vec::with_capacity(4 + n);
        pkt.extend_from_slice(&OP_DATA.to_be_bytes());
        pkt.extend_from_slice(&block.to_be_bytes());
        pkt.extend_from_slice(&payload[..n]);
        let mut acked = false;
        for _try in 0..8 {
            sock.send_to(&pkt, peer)?;
            let deadline = Instant::now() + Duration::from_millis(1200);
            loop {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                sock.set_read_timeout(Some(deadline - now))?;
                match sock.recv_from(&mut buf) {
                    Ok((m, from)) if from == peer && m >= 4 => {
                        let op = u16::from_be_bytes([buf[0], buf[1]]);
                        let b = u16::from_be_bytes([buf[2], buf[3]]);
                        if op == OP_ACK && b == block {
                            acked = true;
                            break;
                        } else if op == OP_ERROR {
                            log(&format!("!! client error on {}: {:?}", req.name, &buf[4..m]));
                            return Ok(());
                        }
                    }
                    Ok(_) => continue,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        break
                    }
                    Err(e) => return Err(e),
                }
            }
            if acked {
                break;
            }
        }
        if !acked {
            log(&format!("!! giving up {} at block {}", req.name, block));
            return Ok(());
        }
        // Short block (including zero-length final block) ends the file.
        if n < req.blksize {
            break;
        }
        off += n as u64;
        block = block.wrapping_add(1);
    }
    let dt = t0.elapsed().as_secs_f64();
    log(&format!(
        "SENT {:<28} {:>11} bytes in {:6.1}s ({:.2} MB/s)",
        req.name,
        size,
        dt,
        if dt > 0.0 { size as f64 / dt / 1e6 } else { 0.0 }
    ));
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    let mut root: Option<PathBuf> = None;
    let mut read_root: Option<PathBuf> = None;
    let mut port: u16 = 6969;
    let mut allow: Vec<Allow> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root = args.get(i).map(PathBuf::from);
            }
            "--read-root" => {
                i += 1;
                read_root = args.get(i).map(PathBuf::from);
            }
            "--port" => {
                i += 1;
                port = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(6969);
            }
            "--allow" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    match Allow::parse(s) {
                        Ok(a) => allow.push(a),
                        Err(e) => {
                            eprintln!("--allow: {e}");
                            return 2;
                        }
                    }
                }
            }
            other => {
                eprintln!("tftp-serve: unknown argument {other}");
                return 2;
            }
        }
        i += 1;
    }
    let Some(root) = root else {
        eprintln!("tftp-serve: --root DIR is required");
        return 2;
    };
    if allow.is_empty() {
        eprintln!("tftp-serve: at least one --allow IP or CIDR is required");
        return 2;
    }
    if let Err(e) = fs::create_dir_all(&root) {
        eprintln!("cannot create root {}: {e}", root.display());
        return 2;
    }
    let root = fs::canonicalize(&root).unwrap_or(root);
    let read_root = read_root.map(|p| fs::canonicalize(&p).unwrap_or(p));
    let sock = match UdpSocket::bind(("0.0.0.0", port)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("bind UDP {port} failed: {e}");
            return 2;
        }
    };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
    log(&format!(
        "tftpsrv(Rust) listening on UDP {}, root={}, read-root={:?}, allow={} rule(s)",
        port,
        root.display(),
        read_root.as_ref().map(|p| p.display().to_string()),
        allow.len()
    ));
    let mut buf = vec![0u8; MAX_BLKSIZE + 16];
    loop {
        let (n, peer) = match sock.recv_from(&mut buf) {
            Ok(x) => x,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue
            }
            Err(e) => {
                log(&format!("recv error: {e}"));
                continue;
            }
        };
        if n < 4 || !allow.iter().any(|a| a.contains(peer.ip())) {
            if n >= 2 {
                send_error(&sock, peer, 2, "access violation");
            }
            continue;
        }
        let op = u16::from_be_bytes([buf[0], buf[1]]);
        if op != OP_RRQ && op != OP_WRQ {
            continue;
        }
        let Some(req) = parse_request(&buf[2..n]) else {
            send_error(&sock, peer, 4, "bad request");
            continue;
        };
        if !safe_name(&req.name) || (req.mode != "octet" && req.mode != "binary" && req.mode != "netascii") {
            send_error(&sock, peer, 2, "bad name or mode");
            continue;
        }
        let res = if op == OP_WRQ {
            recv_upload(&sock, &root, peer, &req)
        } else if let Some(rr) = &read_root {
            let p = rr.join(&req.name);
            if !p.is_file() {
                send_error(&sock, peer, 1, "file not found");
                log(&format!("RRQ {} from {}: not found", req.name, peer.ip()));
                continue;
            }
            send_download(&sock, rr, peer, &req)
        } else {
            send_error(&sock, peer, 2, "read disabled");
            continue;
        };
        if let Err(e) = res {
            log(&format!("!! transfer {} failed: {e}", req.name));
            send_error(&sock, peer, 0, "transfer failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rrq_options() {
        let p = b"system.img\0octet\0blksize\01468\0tsize\00\0";
        let r = parse_request(p).unwrap();
        assert_eq!(r.name, "system.img");
        assert_eq!(r.mode, "octet");
        assert_eq!(r.blksize, 1468);
        assert_eq!(r.tsize, Some(0));
        assert!(r.has_options);
    }

    #[test]
    fn safe_names() {
        assert!(safe_name("p_backup.part00.bin"));
        assert!(safe_name("system.img"));
        assert!(!safe_name("../x"));
        assert!(!safe_name("a/b"));
        assert!(!safe_name(".hidden"));
        assert!(!safe_name(""));
    }

    #[test]
    fn allow_cidr() {
        let a = Allow::parse("127.0.0.1").unwrap();
        assert!(a.contains("127.0.0.1".parse().unwrap()));
        assert!(!a.contains("127.0.0.2".parse().unwrap()));
        let b = Allow::parse("169.254.124.0/24").unwrap();
        assert!(b.contains("169.254.124.222".parse().unwrap()));
        assert!(!b.contains("169.254.125.1".parse().unwrap()));
    }
}
