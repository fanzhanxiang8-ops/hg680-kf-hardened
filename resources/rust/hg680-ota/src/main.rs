//! hg680-ota: verify an OTA bundle, write ONLY the standby A/B slot, fsck it,
//! then arm a Loader trial via hg680-ab. No external crates.
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

#[derive(Debug)]
struct Manifest {
    version: String, kernel: String, dtb: String, rootfs: String,
    sha_kernel: String, sha_dtb: String, sha_rootfs: String,
    hmac: String,
}

fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let mut m = Manifest { version: String::new(), kernel: String::new(), dtb: String::new(), rootfs: String::new(),
                           sha_kernel: String::new(), sha_dtb: String::new(), sha_rootfs: String::new(), hmac: String::new() };
    for (n, raw) in text.lines().enumerate() {
        let l = raw.trim(); if l.is_empty() || l.starts_with('#') { continue; }
        let (k, v) = l.split_once('=').ok_or_else(|| format!("manifest line {}: missing =", n+1))?;
        let v = v.trim().to_string();
        match k.trim() {
            "version" => m.version = v, "kernel" => m.kernel = v, "dtb" => m.dtb = v, "rootfs" => m.rootfs = v,
            "sha256_kernel" => m.sha_kernel = v.to_ascii_lowercase(),
            "sha256_dtb" => m.sha_dtb = v.to_ascii_lowercase(),
            "sha256_rootfs" => m.sha_rootfs = v.to_ascii_lowercase(),
            "hmac_sha256" => m.hmac = v.to_ascii_lowercase(),
            other => return Err(format!("manifest unknown key {other}")),
        }
    }
    for (name, v) in [("version", &m.version), ("kernel", &m.kernel), ("dtb", &m.dtb), ("rootfs", &m.rootfs)] {
        if v.is_empty() || v.contains('/') || v.contains('\\') || v.contains("..") { return Err(format!("bad manifest {name}")); }
    }
    for (name, v) in [("sha256_kernel", &m.sha_kernel), ("sha256_dtb", &m.sha_dtb), ("sha256_rootfs", &m.sha_rootfs)] {
        if v.len() != 64 || !v.chars().all(|c| c.is_ascii_hexdigit()) { return Err(format!("bad {name}")); }
    }
    Ok(m)
}

const K: [u32; 64] = [
    0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
    0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
    0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
    0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];
fn sha256(msg: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19];
    let mut data = msg.to_vec(); let bitlen = (data.len() as u64) * 8; data.push(0x80);
    while data.len() % 64 != 56 { data.push(0); } data.extend_from_slice(&bitlen.to_be_bytes());
    for chunk in data.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([chunk[i*4],chunk[i*4+1],chunk[i*4+2],chunk[i*4+3]]); }
        for i in 16..64 { let s0 = w[i-15].rotate_right(7)^w[i-15].rotate_right(18)^(w[i-15]>>3); let s1 = w[i-2].rotate_right(17)^w[i-2].rotate_right(19)^(w[i-2]>>10); w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1); }
        let (mut a,mut b,mut c,mut d,mut e,mut f,mut g,mut hh)=(h[0],h[1],h[2],h[3],h[4],h[5],h[6],h[7]);
        for i in 0..64 { let s1=e.rotate_right(6)^e.rotate_right(11)^e.rotate_right(25); let ch=(e&f)^((!e)&g); let t1=hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]); let s0=a.rotate_right(2)^a.rotate_right(13)^a.rotate_right(22); let maj=(a&b)^(a&c)^(b&c); let t2=s0.wrapping_add(maj); hh=g;g=f;f=e;e=d.wrapping_add(t1);d=c;c=b;b=a;a=t1.wrapping_add(t2); }
        for (i,v) in [a,b,c,d,e,f,g,hh].iter().enumerate(){h[i]=h[i].wrapping_add(*v);} }
    let mut out=[0u8;32]; for i in 0..8{out[i*4..i*4+4].copy_from_slice(&h[i].to_be_bytes());} out
}
fn hmac_sha256(key:&[u8],msg:&[u8])->[u8;32] {
    let mut k=if key.len()>64{sha256(key).to_vec()}else{key.to_vec()}; k.resize(64,0);
    let mut inner=Vec::with_capacity(64+msg.len()); let mut outer=Vec::with_capacity(64+32);
    for i in 0..64{inner.push(k[i]^0x36);outer.push(k[i]^0x5c);} inner.extend_from_slice(msg); let ih=sha256(&inner); outer.extend_from_slice(&ih); sha256(&outer)
}
fn to_hex(b:&[u8])->String{let mut s=String::new();for x in b{s.push_str(&format!("{x:02x}"));}s}
fn unhex(s:&str)->Option<Vec<u8>>{if s.len()%2!=0{return None;}(0..s.len()/2).map(|i|u8::from_str_radix(&s[i*2..i*2+2],16).ok()).collect()}
impl Manifest {
    fn canonical(&self)->String { format!("version={}\nkernel={}\ndtb={}\nrootfs={}\nsha256_kernel={}\nsha256_dtb={}\nsha256_rootfs={}\n",self.version,self.kernel,self.dtb,self.rootfs,self.sha_kernel,self.sha_dtb,self.sha_rootfs) }
}
fn verify_signature(m:&Manifest,key_path:&Path)->Result<(),String> {
    if m.hmac.len()!=64 || !m.hmac.chars().all(|c|c.is_ascii_hexdigit()) { return Err("manifest missing/invalid hmac_sha256 (unsigned bundle refused)".into()); }
    let text=fs::read_to_string(key_path).map_err(|e|format!("OTA key {}: {e}",key_path.display()))?;
    let key=unhex(text.trim()).ok_or("OTA key file is not valid hex")?;
    if key.len()!=32 { return Err(format!("OTA key must be 32 bytes (64 hex), got {}",key.len())); }
    let expect=to_hex(&hmac_sha256(&key,m.canonical().as_bytes()));
    let mut diff=0u8; for (a,b) in expect.bytes().zip(m.hmac.bytes()){diff|=a^b;}
    if diff!=0 { return Err("manifest HMAC-SHA256 signature mismatch (bundle tampered/not signed by this device's OTA key)".into()); }
    Ok(())
}

fn active_slot(state_text: &str) -> Result<(char, String), String> {
    let mut active = None; let mut trial = String::new();
    for raw in state_text.lines() {
        if let Some(v) = raw.strip_prefix("active=") { active = v.trim().chars().next(); }
        if let Some(v) = raw.strip_prefix("trial=") { trial = v.trim().to_string(); }
    }
    let a = active.ok_or("no active in state")?;
    if a != 'a' && a != 'b' { return Err("bad active slot".into()); }
    Ok((a, trial))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let out = Command::new("sha256sum").arg(path).output().map_err(|e| format!("sha256sum: {e}"))?;
    if !out.status.success() { return Err(format!("sha256sum failed for {}", path.display())); }
    let s = String::from_utf8_lossy(&out.stdout);
    let h = s.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if h.len() != 64 { Err(format!("bad sha256sum output for {}", path.display())) } else { Ok(h) }
}

fn run_check(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("{what}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

fn copy_atomic(src: &Path, dst: &Path) -> Result<u64, String> {
    let mut input = File::open(src).map_err(|e| format!("open {}: {e}", src.display()))?;
    let tmp = dst.with_extension("ota-new");
    let mut output = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    let n = io::copy(&mut input, &mut output).map_err(|e| format!("copy: {e}"))?;
    output.sync_all().map_err(|e| format!("fsync: {e}"))?; drop(output);
    fs::rename(&tmp, dst).map_err(|e| format!("rename {}: {e}", dst.display()))?;
    Ok(n)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let get = |k: &str| args.windows(2).find(|w| w[0] == k).map(|w| w[1].clone());
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("hg680-ota stage --bundle DIR --state FILE --ab-root DIR --rootfs-a DEV --rootfs-b DEV [--key FILE] [--ab-bin PATH] [--dry-run]\n       hg680-ota verify --bundle DIR [--key FILE]");
        return ExitCode::SUCCESS;
    }
    let result: Result<String, String> = (|| {
        if args.first().map(String::as_str) == Some("verify") {
            let bundle=PathBuf::from(get("--bundle").ok_or("--bundle required")?);
            let key=PathBuf::from(get("--key").unwrap_or_else(||"/data/.hg680/ota.key".into()));
            let m=parse_manifest(&fs::read_to_string(bundle.join("manifest")).map_err(|e|format!("manifest: {e}"))?)?;
            verify_signature(&m,&key)?;
            return Ok(format!("SIGNATURE OK version={} key={}",m.version,key.display()));
        }
        if args.first().map(String::as_str) != Some("stage") { return Err("usage: hg680-ota stage --bundle DIR ...".into()); }
        let bundle = PathBuf::from(get("--bundle").ok_or("--bundle required")?);
        let state = PathBuf::from(get("--state").ok_or("--state required")?);
        let ab_root = PathBuf::from(get("--ab-root").ok_or("--ab-root required")?);
        let rootfs_a = get("--rootfs-a").ok_or("--rootfs-a required")?;
        let rootfs_b = get("--rootfs-b").ok_or("--rootfs-b required")?;
        let ab_bin = get("--ab-bin").unwrap_or_else(|| "/usr/local/bin/hg680-ab".into());
        let dry = args.iter().any(|a| a == "--dry-run");
        let st = fs::read_to_string(&state).map_err(|e| format!("state: {e}"))?;
        let (active, trial) = active_slot(&st)?;
        if !trial.is_empty() { return Err("refusing: a trial is already pending".into()); }
        let target = if active == 'a' { 'b' } else { 'a' };
        let rootfs_dev = if target == 'a' { rootfs_a } else { rootfs_b };
        let m = parse_manifest(&fs::read_to_string(bundle.join("manifest")).map_err(|e| format!("manifest: {e}"))?)?;
        let key=PathBuf::from(get("--key").unwrap_or_else(||"/data/.hg680/ota.key".into()));
        verify_signature(&m,&key)?;
        println!("  manifest HMAC-SHA256 signature OK (key={})",key.display());
        let kp = bundle.join(&m.kernel); let dp = bundle.join(&m.dtb); let rp = bundle.join(&m.rootfs);
        println!("OTA version={} active={} target={} rootfs_dev={} dry_run={}", m.version, active, target, rootfs_dev, dry);
        for (name, p, expect) in [("kernel", &kp, &m.sha_kernel), ("dtb", &dp, &m.sha_dtb), ("rootfs", &rp, &m.sha_rootfs)] {
            let got = sha256_file(p)?; let sz = fs::metadata(p).map_err(|e| format!("stat {}: {e}", p.display()))?.len();
            println!("  {name}: {sz} bytes sha256={got}");
            if &got != expect { return Err(format!("{name} sha256 mismatch")); }
            if name == "kernel" && sz < 1_000_000 { return Err("kernel too small".into()); }
            if name == "dtb" && sz < 1024 { return Err("dtb too small".into()); }
            if name == "rootfs" && (sz < 1_000_000 || sz > 1024*1024*1024) { return Err("rootfs size outside allowed range".into()); }
        }
        run_check(Command::new("e2fsck").args(["-fn"]).arg(&rp), "pre-write e2fsck -fn")?;
        if dry { return Ok(format!("DRY-RUN OK: would write standby {target} only and begin-trial {}", m.version)); }
        // Active slot filesystem is never opened for writing.
        let target_dir = ab_root.join(target.to_string());
        fs::create_dir_all(&target_dir).map_err(|e| format!("mkdir {}: {e}", target_dir.display()))?;
        let nk = copy_atomic(&kp, &target_dir.join("Image"))?;
        let nd = copy_atomic(&dp, &target_dir.join("dtb"))?;
        println!("  wrote standby kernels: Image={nk} dtb={nd}");
        let mut src = File::open(&rp).map_err(|e| format!("open rootfs: {e}"))?;
        let mut dst = OpenOptions::new().write(true).open(&rootfs_dev).map_err(|e| format!("open rootfs dev: {e}"))?;
        let written = io::copy(&mut src, &mut dst).map_err(|e| format!("write rootfs dev: {e}"))?;
        dst.sync_all().map_err(|e| format!("fsync rootfs dev: {e}"))?; drop(dst);
        let _ = Command::new("sync").status();
        println!("  wrote rootfs standby: {written} bytes to {rootfs_dev}");
        run_check(Command::new("e2fsck").args(["-fy"]).arg(&rootfs_dev), "post-write e2fsck -fy")?;
        let out = Command::new(&ab_bin).args(["--state", &state.to_string_lossy(), "begin-trial", "--slot", &target.to_string(), "--version", &m.version]).output().map_err(|e| format!("hg680-ab: {e}"))?;
        if !out.status.success() { return Err(format!("begin-trial failed: {}", String::from_utf8_lossy(&out.stderr))); }
        Ok(format!("STAGED standby={target} version={} -> trial armed; reboot required", m.version))
    })();
    match result { Ok(s) => { println!("{s}"); ExitCode::SUCCESS }, Err(e) => { eprintln!("hg680-ota: {e}"); ExitCode::from(1) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    const H: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    #[test]
    fn manifest_and_state() {
        let text = format!("version=v2\nkernel=Image\ndtb=dtb\nrootfs=rootfs.ext4\nsha256_kernel={H}\nsha256_dtb={H}\nsha256_rootfs={H}\n");
        let m = parse_manifest(&text).unwrap(); assert_eq!(m.version, "v2");
        assert_eq!(active_slot("active=a\ntrial=\n").unwrap(), ('a', String::new()));
        assert_eq!(active_slot("active=b\ntrial=a\n").unwrap().0, 'b');
        assert!(parse_manifest(&text.replace("kernel=Image", "kernel=../Image")).is_err());
        assert!(parse_manifest(&text.replace("sha256_dtb=", "sha256_dtb=x")).is_err());
    }
    #[test] fn hmac_vector() { let key=vec![0x0bu8;20]; assert_eq!(to_hex(&hmac_sha256(&key,b"Hi There")),"b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"); }
}
