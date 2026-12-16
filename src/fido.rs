use crate::http::Http;
use crate::i18n::trn;
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

const RAW: &str = "https://raw.githubusercontent.com/pbatard/Fido/master/Fido.ps1";
const TTL_URL: f64 = 12.0 * 3600.0;
const TTL_SCRIPT: u64 = 24 * 3600;
const MIN_GAP: u64 = 8;

pub fn blocked_msg() -> &'static str {
    trn("microsoft_rejected_the_automated_request")
}

#[derive(Debug)]
pub struct FidoBlocked(pub String);
impl std::fmt::Display for FidoBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for FidoBlocked {}

static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn key(src: &Value) -> String {
    ["win", "rel", "lang", "arch", "ed"].iter().map(|k| src.get(*k).and_then(|v| v.as_str()).unwrap_or("").to_string()).collect::<Vec<_>>().join("|")
}

fn cache_file(base: &Path) -> PathBuf {
    base.join("fido").join("urls.json")
}

pub fn cached_url(src: &Value, base: &Path) -> Option<String> {
    let d: Value = serde_json::from_str(&std::fs::read_to_string(cache_file(base)).ok()?).ok()?;
    let e = d.get(key(src))?;
    let (t, url) = (e.get("t")?.as_f64()?, e.get("url")?.as_str()?);
    (now() - t < TTL_URL).then(|| url.to_string())
}

fn store(src: &Value, base: &Path, url: &str) {
    let f = cache_file(base);
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let mut d: Value = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}));
    d[key(src)] = json!({"url": url, "t": now()});
    let _ = std::fs::write(f, d.to_string());
}

async fn ensure_fido(http: &Http, base: &Path) -> Result<PathBuf> {
    let d = base.join("fido");
    std::fs::create_dir_all(&d)?;
    let f = d.join("Fido.ps1");
    if let Ok(m) = std::fs::metadata(&f) {
        let fresh = m.modified().ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs() < TTL_SCRIPT).unwrap_or(false);
        if m.len() > 10_000 && fresh {
            return Ok(f);
        }
    }
    let r = http.get(RAW).send().await?.error_for_status()?.bytes().await?;
    if !r.iter().take(600).copied().collect::<Vec<u8>>().windows(4).any(|w| w == b"Fido") {
        bail!("{}", crate::tr!("downloaded_fido_ps1_is_invalid"));
    }
    let bom = [0xEFu8, 0xBB, 0xBF];
    let mut out = Vec::new();
    if !r.starts_with(&bom) {
        out.extend(bom);
    }
    out.extend(r.iter());
    std::fs::write(&f, out)?;
    Ok(f)
}

#[cfg(windows)]
async fn run_ps(args: Vec<String>) -> Result<String> {
    let mut cmd = tokio::process::Command::new("powershell");
    cmd.args(args).creation_flags(0x0800_0000);
    let out = tokio::time::timeout(Duration::from_secs(180), cmd.output()).await.map_err(|_| anyhow!("{}", crate::tr!("fido_timed_out_180_s")))??;
    Ok(format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string())
}

#[cfg(not(windows))]
async fn run_ps(_args: Vec<String>) -> Result<String> {
    bail!("{}", crate::tr!("fido_requires_windows_powershell"))
}

async fn run(http: &Http, src: &Value, base: &Path) -> Result<String> {
    let ps = ensure_fido(http, base).await?;
    let g = |k: &str, d: &str| src.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string();
    let lang = g("lang", "French");
    let mut tries: Vec<String> = Vec::new();
    for l in [lang.clone(), format!("^{}$", lang), format!("{}$", lang)] {
        if !tries.contains(&l) {
            tries.push(l);
        }
    }
    let sentinel = Regex::new(r"(?i)sentinel|715-123130|banned|regulatory|anonymi").unwrap();
    let lang_rx = Regex::new(r"(?i)lang").unwrap();
    let mut last = String::new();
    for attempt in tries {
        let mut args: Vec<String> = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"].iter().map(|s| s.to_string()).collect();
        args.push(ps.to_string_lossy().into_owned());
        for (k, v) in [("-Win", g("win", "")), ("-Rel", g("rel", "Latest")), ("-Lang", attempt), ("-Arch", g("arch", "x64"))] {
            args.push(k.into());
            args.push(v);
        }
        args.push("-GetUrl".into());
        if !g("ed", "").is_empty() {
            args.push("-Ed".into());
            args.push(g("ed", ""));
        }
        let out = run_ps(args).await?;
        if let Some(url) = out.lines().rev().map(|l| l.trim()).find(|l| l.starts_with("https://")) {
            return Ok(url.to_string());
        }
        if sentinel.is_match(&out) {
            return Err(FidoBlocked(blocked_msg().into()).into());
        }
        last = out;
        if !lang_rx.is_match(&last) {
            break;
        }
    }
    let tail: String = last.split_whitespace().collect::<Vec<_>>().join(" ");
    let tail: String = tail.chars().rev().take(500).collect::<Vec<_>>().into_iter().rev().collect();
    Err(anyhow!("{}", crate::tr!("fido", if tail.is_empty() { trn("no_url_returned").to_string() } else { tail })))
}

pub async fn get_iso_url(http: &Http, src: &Value, base: &Path) -> Result<String> {
    if !cfg!(windows) {
        bail!("{}", crate::tr!("fido_requires_windows_powershell"));
    }
    if let Some(u) = cached_url(src, base) {
        return Ok(u);
    }
    let lock = LAST.get_or_init(|| Mutex::new(None));
    let mut last = lock.lock().await;
    if let Some(u) = cached_url(src, base) {
        return Ok(u);
    }
    if let Some(t) = *last {
        let wait = Duration::from_secs(MIN_GAP).saturating_sub(t.elapsed());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
    let res = run(http, src, base).await;
    *last = Some(Instant::now());
    let url = res?;
    store(src, base, &url);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rf-fido-test-{}", std::process::id()));
        let src = json!({"win": "Windows 11", "lang": "French"});
        assert!(cached_url(&src, &dir).is_none());
        store(&src, &dir, "https://x/y.iso");
        assert_eq!(cached_url(&src, &dir).as_deref(), Some("https://x/y.iso"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
