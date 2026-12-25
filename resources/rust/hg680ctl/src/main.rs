//! hg680ctl — dependency-free host tooling for the HG680-KF box.
//!
//! Implemented so far:
//!   verify <dir>     verify every *.crc sidecar in a U-Boot/TFTP backup dir
//!   crc32 <file>     print IEEE CRC32 and size of a file
//!   mac <deviceinfo> read factory MAC from the first 17 ASCII bytes
//!   version
//!
//! Planned next: TFTP server (WRQ/RRQ) and U-Boot serial flasher in Rust.

use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod tftp;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> ExitCode {
    eprintln!(
        "hg680ctl {VERSION} — HG680-KF host toolbox (Rust, no external deps)\n\
         \n\
         USAGE:\n\
         hg680ctl verify <backup-dir>   verify *.crc sidecars (format: '<hex crc32> <size>')\n\
         hg680ctl crc32 <file>          compute IEEE CRC32 and byte size\n\
         hg680ctl mac <deviceinfo>      print factory MAC from deviceinfo backup/partition\n\
         hg680ctl tftp-serve --root DIR [--read-root DIR] --allow IP|CIDR [--port 6969]\n\
                                        Rust TFTP server: WRQ uploads to root, RRQ from read-root\n\
         hg680ctl version\n\
         \n\
         verify checks every <name>.crc against <name> (e.g. p_boot.bin.crc / p_boot.bin).\n\
         It returns 0 only when all checks pass."
    );
    ExitCode::from(2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Crc32 {
    state: u32,
}

impl Crc32 {
    fn new() -> Self {
        Self { state: 0xFFFF_FFFF }
    }
    fn update(&mut self, data: &[u8]) {
        let mut crc = self.state;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        self.state = crc;
    }
    fn finish(self) -> u32 {
        !self.state
    }
}

fn crc32_reader<R: Read>(mut r: R) -> io::Result<(u32, u64)> {
    let mut c = Crc32::new();
    // Heap-allocated: a 1 MiB array on the stack overflows the default
    // Windows main-thread stack when linked with rust-lld.
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        c.update(&buf[..n]);
        size += n as u64;
    }
    Ok((c.finish(), size))
}

fn crc32_file(path: &Path) -> io::Result<(u32, u64)> {
    let f = fs::File::open(path)?;
    crc32_reader(io::BufReader::new(f))
}

fn read_factory_mac(path: &Path) -> io::Result<Option<String>> {
    let mut buf = [0u8; 17];
    let mut f = fs::File::open(path)?;
    let mut got = 0;
    while got < buf.len() {
        let n = f.read(&mut buf[got..])?;
        if n == 0 {
            return Ok(None);
        }
        got += n;
    }
    let s = match std::str::from_utf8(&buf) {
        Ok(s) => s.to_ascii_uppercase(),
        Err(_) => return Ok(None),
    };
    let valid = s.len() == 17
        && s.split(':').count() == 6
        && s.split(':').all(|g| g.len() == 2 && g.chars().all(|c| c.is_ascii_hexdigit()));
    Ok(if valid { Some(s) } else { None })
}

#[derive(Debug, PartialEq, Eq)]
struct Sidecar {
    crc: u32,
    size: u64,
}

fn parse_sidecar(text: &str) -> Option<Sidecar> {
    let mut it = text.split_whitespace();
    let crc_s = it.next()?;
    let size_s = it.next()?;
    if it.next().is_some() {
        return None;
    }
    let crc = u32::from_str_radix(crc_s.trim_start_matches("0x"), 16).ok()?;
    let size: u64 = size_s.parse().ok()?;
    Some(Sidecar { crc, size })
}

fn cmd_verify(dir: &Path) -> ExitCode {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cannot read directory {}: {e}", dir.display());
            return ExitCode::from(2);
        }
    };
    let mut crcs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("crc"))
        .collect();
    crcs.sort();
    if crcs.is_empty() {
        eprintln!("no *.crc files in {}", dir.display());
        return ExitCode::from(2);
    }
    let mut good = 0usize;
    let mut bad = 0usize;
    for side in &crcs {
        let target = side.with_extension(""); // p_boot.bin.crc -> p_boot.bin
        let name = target.file_name().and_then(|s| s.to_str()).unwrap_or("?");
        let text = match fs::read_to_string(side) {
            Ok(t) => t,
            Err(e) => {
                println!("BAD   {name:28} cannot read sidecar: {e}");
                bad += 1;
                continue;
            }
        };
        let want = match parse_sidecar(&text) {
            Some(s) => s,
            None => {
                println!("BAD   {name:28} malformed sidecar {:?}", text.trim());
                bad += 1;
                continue;
            }
        };
        match crc32_file(&target) {
            Ok((crc, size)) => {
                if crc == want.crc && size == want.size {
                    println!("OK    {name:28} {size:>12} bytes  crc32={crc:08x}");
                    good += 1;
                } else {
                    println!(
                        "BAD   {name:28} got size={size} crc={crc:08x}, want size={} crc={:08x}",
                        want.size, want.crc
                    );
                    bad += 1;
                }
            }
            Err(e) => {
                println!("BAD   {name:28} cannot read image: {e}");
                bad += 1;
            }
        }
    }
    println!("\nSUMMARY: {good} OK, {bad} BAD (of {})", crcs.len());
    if bad == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("version") | Some("--version") | Some("-V") => {
            println!("hg680ctl {VERSION}");
            ExitCode::SUCCESS
        }
        Some("verify") if args.len() == 2 => cmd_verify(Path::new(&args[1])),
        Some("crc32") if args.len() == 2 => match crc32_file(Path::new(&args[1])) {
            Ok((crc, size)) => {
                println!("{crc:08x}  {size}  {}", args[1]);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("cannot read {}: {e}", args[1]);
                ExitCode::from(1)
            }
        },
        Some("mac") if args.len() == 2 => match read_factory_mac(Path::new(&args[1])) {
            Ok(Some(m)) => {
                println!("{m}");
                ExitCode::SUCCESS
            }
            Ok(None) => {
                eprintln!("no valid factory MAC (17 ASCII chars) at start of {}", args[1]);
                ExitCode::from(1)
            }
            Err(e) => {
                eprintln!("cannot read {}: {e}", args[1]);
                ExitCode::from(1)
            }
        },
        Some("tftp-serve") => match tftp::run(&args[1..]) {
            0 => ExitCode::SUCCESS,
            n => ExitCode::from(n as u8),
        },
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known_vector() {
        let mut c = Crc32::new();
        c.update(b"123456789");
        assert_eq!(c.finish(), 0xCBF4_3926);
    }

    #[test]
    fn crc_chunked_matches_one_shot() {
        let data: Vec<u8> = (0..10000u32).map(|i| (i * 37) as u8).collect();
        let mut c = Crc32::new();
        for chunk in data.chunks(137) {
            c.update(chunk);
        }
        let mut one = Crc32::new();
        one.update(&data);
        assert_eq!(c.finish(), one.finish());
    }

    #[test]
    fn sidecar_parse() {
        assert_eq!(parse_sidecar("ad3b811e 2097152\n"), Some(Sidecar { crc: 0xAD3B_811E, size: 2_097_152 }));
        assert_eq!(parse_sidecar("0x1147406a 4194304"), Some(Sidecar { crc: 0x1147_406A, size: 4_194_304 }));
        assert_eq!(parse_sidecar("nope"), None);
        assert_eq!(parse_sidecar("123 456 extra"), None);
    }
}
