use crate::catalog::{app_dir, gh_headers, vkey};
use crate::i18n::trn;
use crate::downloader::{download, sha256_file, DlError, Progress, Token};
use crate::http::{Http, RESOLVE_TIMEOUT};
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};

const API: &str = "https://api.github.com/repos/pbatard/rufus/releases/latest";

pub fn rufus_dir() -> PathBuf {
    let d = app_dir().join("rufus");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn rx() -> Regex {
    let arm = matches!(std::env::consts::ARCH, "aarch64" | "arm64");
    Regex::new(&format!(r"^rufus-(?P<v>\d+(?:\.\d+)+){}\.exe$", if arm { "_arm64" } else { "" })).unwrap()
}

pub fn installed() -> Option<(String, PathBuf)> {
    let r = rx();
    let mut best: Option<(String, PathBuf)> = None;
    for e in std::fs::read_dir(rufus_dir()).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(m) = r.captures(&name) {
            let v = m["v"].to_string();
            if best.as_ref().map(|(bv, _)| vkey(&v) > vkey(bv)).unwrap_or(true) {
                best = Some((v, e.path()));
            }
        }
    }
    best
}

pub async fn latest(http: &Http) -> Result<(String, Value)> {
    let mut rb = http.get(API).timeout(RESOLVE_TIMEOUT);
    if let Some(a) = gh_headers() {
        rb = rb.header(reqwest::header::AUTHORIZATION, a);
    }
    let rel: Value = rb.send().await?.error_for_status()?.json().await?;
    let r = rx();
    let a = rel["assets"].as_array().and_then(|a| a.iter().find(|x| r.is_match(x["name"].as_str().unwrap_or(""))));
    let a = a.ok_or_else(|| anyhow!("{}", crate::tr!("no_rufus_executable_found_in")))?;
    let v = r.captures(a["name"].as_str().unwrap_or("")).map(|m| m["v"].to_string()).unwrap_or_default();
    Ok((v, a.clone()))
}

pub async fn install(http: &Http, log: &(dyn Fn(String) + Send + Sync), cancel: &Token, cb: &Progress) -> Result<PathBuf> {
    let (ver, a) = latest(http).await?;
    let name = a["name"].as_str().unwrap_or("rufus.exe").to_string();
    let dest = rufus_dir().join(&name);
    if dest.exists() {
        log(crate::tr!("rufus_already_present", ver));
        return Ok(dest);
    }
    log(crate::tr!("downloading_rufus", ver));
    let part = rufus_dir().join(format!("{}.part", name));
    download(http, a["browser_download_url"].as_str().unwrap_or(""), &part, cb, cancel, &[]).await.map_err(|e| anyhow!(e.to_string()))?;
    if let Some(d) = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")) {
        let got = sha256_file(&part, &|_, _| {}, cancel).map_err(|e: DlError| anyhow!(e.to_string()))?;
        if got != d {
            let _ = std::fs::remove_file(&part);
            bail!("{}", crate::tr!("rufus_sha256_invalid"));
        }
        log(trn("rufus_sha256_verified").into());
    }
    std::fs::rename(&part, &dest)?;
    if let Ok(rd) = std::fs::read_dir(rufus_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("rufus-") && n.ends_with(".exe") && e.path() != dest {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(dest)
}

pub fn launch(exe: &Path, iso: Option<&Path>) -> std::io::Result<std::process::Child> {
    let mut c = std::process::Command::new(exe);
    if let Some(i) = iso {
        c.arg("-i").arg(i);
    }
    c.current_dir(exe.parent().unwrap_or(Path::new("."))).spawn()
}
