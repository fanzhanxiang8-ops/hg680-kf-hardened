//! hg680-ab: tiny A/B state engine for the HG680-KF Loader and health agent.
//!
//! State is a small key=value text file on persistent /data (or raw state
//! partition), written atomically with fsync + rename. The same static binary
//! is included in the Loader initramfs and in both main rootfs slots.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    format: u32,
    active: char,
    trial: Option<char>,
    tries: u32,
    max_tries: u32,
    good_a: bool,
    good_b: bool,
    version_a: String,
    version_b: String,
}

fn slot_char(s: &str) -> Result<char, String> {
    match s {
        "a" | "A" => Ok('a'),
        "b" | "B" => Ok('b'),
        _ => Err(format!("invalid slot {s:?} (use a or b)")),
    }
}

impl Default for State {
    fn default() -> Self {
        Self { format: 1, active: 'a', trial: None, tries: 0, max_tries: 3,
               good_a: true, good_b: false, version_a: "baseline".into(), version_b: String::new() }
    }
}

impl State {
    fn version(&self, slot: char) -> &str {
        if slot == 'a' { &self.version_a } else { &self.version_b }
    }
    fn set_version(&mut self, slot: char, v: &str) {
        if slot == 'a' { self.version_a = v.to_string() } else { self.version_b = v.to_string() }
    }
    fn is_good(&self, slot: char) -> bool {
        if slot == 'a' { self.good_a } else { self.good_b }
    }
    fn set_good(&mut self, slot: char, good: bool) {
        if slot == 'a' { self.good_a = good } else { self.good_b = good }
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut s = State { format: 0, active: 'a', trial: None, tries: 0, max_tries: 3,
                            good_a: false, good_b: false, version_a: String::new(), version_b: String::new() };
        let mut seen_active = false;
        for (ln, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let (k, v) = line.split_once('=').ok_or_else(|| format!("line {}: missing '='", ln + 1))?;
            match k.trim() {
                "format" => s.format = v.trim().parse().map_err(|_| "bad format".to_string())?,
                "active" => { s.active = slot_char(v.trim())?; seen_active = true; }
                "trial" => { let v = v.trim(); s.trial = if v.is_empty() { None } else { Some(slot_char(v)?) }; }
                "tries" => s.tries = v.trim().parse().map_err(|_| "bad tries".to_string())?,
                "max_tries" => s.max_tries = v.trim().parse().map_err(|_| "bad max_tries".to_string())?,
                "good_a" => s.good_a = v.trim() == "1",
                "good_b" => s.good_b = v.trim() == "1",
                "version_a" => s.version_a = v.trim().to_string(),
                "version_b" => s.version_b = v.trim().to_string(),
                other => return Err(format!("line {}: unknown key {other}", ln + 1)),
            }
        }
        if s.format != 1 || !seen_active { return Err("bad or incomplete state".into()); }
        if s.max_tries == 0 || s.max_tries > 100 { return Err("max_tries out of range".into()); }
        if s.trial == Some(s.active) { return Err("trial equals active".into()); }
        for v in [&s.version_a, &s.version_b] {
            if v.contains('\n') || v.contains('\r') { return Err("newline in version".into()); }
        }
        Ok(s)
    }

    fn serialize(&self) -> String {
        format!("format={}\nactive={}\ntrial={}\ntries={}\nmax_tries={}\ngood_a={}\ngood_b={}\nversion_a={}\nversion_b={}\n",
            self.format, self.active, self.trial.map(|c| c.to_string()).unwrap_or_default(),
            self.tries, self.max_tries, self.good_a as u8, self.good_b as u8, self.version_a, self.version_b)
    }
}

fn load(path: &Path) -> Result<State, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    State::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn save(path: &Path, st: &State) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    f.write_all(st.serialize().as_bytes()).map_err(|e| format!("write: {e}"))?;
    f.sync_all().map_err(|e| format!("fsync: {e}"))?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))?;
    if let Some(dir) = path.parent() {
        if let Ok(d) = File::open(dir) { let _ = d.sync_all(); }
    }
    Ok(())
}

fn get_opt(args: &[String], key: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].clone())
}

fn usage() -> ExitCode {
    eprintln!("hg680-ab 0.1.0 — tiny A/B state engine\n\
Usage: hg680-ab --state FILE <command>\n\
  init [--slot a|b] [--version TEXT]\n\
  status\n\
  begin-trial --slot a|b --version TEXT     stage standby slot for next boot\n\
  loader-step                               Loader calls before kexec; prints shell vars\n\
  commit --slot a|b                         health daemon commits successful trial\n\
  mark-bad --slot a|b                       mark slot bad / clear trial\n");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(state_path) = get_opt(&args, "--state").map(PathBuf::from) else { return usage(); };
    let mut i = 0; let mut command: Option<&str> = None; let mut rest: Vec<String> = Vec::new();
    while i < args.len() {
        if args[i] == "--state" { i += 2; continue; }
        if command.is_none() { command = Some(args[i].as_str()); } else { rest.push(args[i].clone()); }
        i += 1;
    }
    let Some(command) = command else { return usage(); };
    let result: Result<String, String> = match command {
        "init" => {
            let mut st = State::default();
            if let Some(s) = get_opt(&rest, "--slot") { match slot_char(&s) { Ok(c) => { st.active = c; st.good_a = c == 'a'; st.good_b = c == 'b'; }, Err(e) => return fail(&e) } }
            if let Some(v) = get_opt(&rest, "--version") { st.set_version(st.active, &v); }
            save(&state_path, &st).map(|_| "initialized".into())
        }
        "status" => load(&state_path).map(|st| { let mut out = format!("active={} trial={} tries={}/{} good_a={} good_b={} versions: a={:?} b={:?}",
            st.active, st.trial.map(|c| c.to_string()).unwrap_or_else(|| "-".into()), st.tries, st.max_tries, st.good_a, st.good_b, st.version_a, st.version_b);
            out.push('\n'); out }),
        "begin-trial" => (|| -> Result<String, String> {
            let Some(slot_s) = get_opt(&rest, "--slot") else { return Err("--slot required".into()); };
            let slot = slot_char(&slot_s)?;
            let Some(version) = get_opt(&rest, "--version") else { return Err("--version required".into()); };
            if version.is_empty() || version.contains('\n') || version.contains('\r') { return Err("bad version".into()); }
            let mut st = load(&state_path)?;
            if slot == st.active { return Err("standby slot must differ from active".into()); }
            if st.trial.is_some() { return Err("a trial is already pending".into()); }
            st.set_version(slot, &version);
            st.set_good(slot, false);
            st.trial = Some(slot); st.tries = 0;
            save(&state_path, &st).map(|_| format!("trial={slot} version={version}"))
        })(),
        "loader-step" => (|| -> Result<String, String> {
            let mut st = load(&state_path)?;
            if let Some(tslot) = st.trial {
                st.tries = st.tries.saturating_add(1);
                if st.tries > st.max_tries || !st.is_good(st.active) {
                    let old = st.active;
                    st.trial = None; st.tries = 0; st.set_good(tslot, false);
                    save(&state_path, &st)?;
                    Ok(format!("AB_ACTION=boot\nAB_SLOT={old}\nAB_TRIAL=0\nAB_REASON=retry_exhausted\n"))
                } else {
                    save(&state_path, &st)?;
                    Ok(format!("AB_ACTION=boot\nAB_SLOT={tslot}\nAB_TRIAL=1\nAB_TRIES={}/{}\n", st.tries, st.max_tries))
                }
            } else {
                if !st.is_good(st.active) {
                    Ok("AB_ACTION=rescue\nAB_SLOT=\nAB_TRIAL=0\nAB_REASON=no_good_slot\n".into())
                } else {
                    Ok(format!("AB_ACTION=boot\nAB_SLOT={}\nAB_TRIAL=0\n", st.active))
                }
            }
        })(),
        "commit" => (|| -> Result<String, String> {
            let Some(slot_s) = get_opt(&rest, "--slot") else { return Err("--slot required".into()); };
            let slot = slot_char(&slot_s)?;
            let mut st = load(&state_path)?;
            if st.trial != Some(slot) { return Err(format!("slot {slot} is not current trial")); }
            st.active = slot; st.trial = None; st.tries = 0; st.set_good(slot, true);
            save(&state_path, &st)?;
            Ok(format!("committed active={slot} version={}", st.version(slot)))
        })(),
        "mark-bad" => (|| -> Result<String, String> {
            let Some(slot_s) = get_opt(&rest, "--slot") else { return Err("--slot required".into()); };
            let slot = slot_char(&slot_s)?;
            let mut st = load(&state_path)?;
            if slot == st.active { return Err("refusing to mark active slot bad".into()); }
            st.set_good(slot, false);
            if st.trial == Some(slot) { st.trial = None; }
            st.tries = 0;
            save(&state_path, &st)?;
            Ok(format!("marked slot {slot} bad"))
        })(),
        other => Err(format!("unknown command {other}")),
    };
    match result {
        Ok(out) => { print!("{out}"); if !out.ends_with('\n') { println!(); } ExitCode::SUCCESS }
        Err(e) => fail(&e),
    }
}

fn fail(e: &str) -> ExitCode {
    eprintln!("hg680-ab: {e}");
    ExitCode::from(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp_state(name: &str) -> PathBuf {
        let mut p = env::temp_dir(); p.push(format!("hg680_ab_test_{name}.state")); let _ = fs::remove_file(&p); p
    }
    #[test]
    fn roundtrip() {
        let mut s = State::default(); s.active = 'b'; s.trial = Some('a'); s.tries = 2; s.version_b = "v2".into();
        let t = s.serialize(); assert_eq!(State::parse(&t).unwrap(), s);
    }
    #[test]
    fn trial_try_and_fallback() {
        let p = tmp_state("fallback");
        let mut s = State::default(); save(&p, &s).unwrap();
        s.trial = Some('b'); s.tries = 0; s.set_version('b', "v2"); save(&p, &s).unwrap();
        for n in 1..=3 {
            let mut st = load(&p).unwrap(); st.tries += 1; save(&p, &st).unwrap();
            assert_eq!(load(&p).unwrap().tries, n);
        }
        let mut st = load(&p).unwrap(); st.tries = 4; save(&p, &st).unwrap();
        // simulate loader-step fallback branch
        assert!(st.tries > st.max_tries);
        st.trial = None; st.tries = 0; st.set_good('b', false); save(&p, &st).unwrap();
        let fin = load(&p).unwrap(); assert_eq!(fin.active, 'a'); assert!(!fin.good_b);
        let _ = fs::remove_file(&p);
    }
    #[test]
    fn rejects_bad_state() {
        assert!(State::parse("format=1\nactive=c\n").is_err());
        assert!(State::parse("format=1\nactive=a\ntrial=a\n").is_err());
        assert!(State::parse("format=1\nfoo=bar\n").is_err());
    }
}
