use crate::catalog::vkey;
use crate::http::Http;
use anyhow::{anyhow, bail, Result};
use sha2::{Digest, Sha256};

const API: &str = "https://api.github.com/repos/TitouanRoger/RescueForge/releases/latest";
const ASSET: &str = "RescueForge.exe";

#[derive(Clone, Debug)]
pub struct Info {
    pub tag: String,
    pub page: String,
    pub asset: Option<String>,
    pub sha: Option<String>,
}

pub async fn newer_release(http: &Http) -> Option<Info> {
    let r = http.get(API).header("Accept", "application/vnd.github+json").send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: serde_json::Value = r.json().await.ok()?;
    let tag = v.get("tag_name")?.as_str()?.to_string();
    if vkey(&tag) <= vkey(env!("CARGO_PKG_VERSION")) {
        return None;
    }
    let page = v.get("html_url")?.as_str()?.to_string();
    let url_of = |name: &str| {
        v.get("assets")?.as_array()?.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name)).and_then(|a| a.get("browser_download_url")?.as_str().map(String::from))
    };
    Some(Info { tag, page, asset: url_of(ASSET), sha: url_of(&format!("{}.sha256", ASSET)) })
}

pub async fn download_and_replace(http: &Http, info: &Info) -> Result<()> {
    if !cfg!(windows) {
        bail!("{}", crate::tr!("automatic_update_is_only_available"));
    }
    let asset = info.asset.as_deref().ok_or_else(|| anyhow!("{}", crate::tr!("no_file_in_the_release", ASSET)))?;
    let bytes = http.get(asset).send().await?.error_for_status()?.bytes().await?;
    if bytes.len() < 1_000_000 || !bytes.starts_with(b"MZ") {
        bail!("{}", crate::tr!("the_downloaded_file_is_not"));
    }
    if let Some(sha_url) = &info.sha {
        let txt = http.get(sha_url).send().await?.error_for_status()?.text().await?;
        let expected = txt.split_whitespace().next().unwrap_or("").to_lowercase();
        let got = hex::encode(Sha256::digest(&bytes));
        if expected != got {
            bail!("{}", crate::tr!("sha256_hash_differs_update_refused"));
        }
    }
    let exe = std::env::current_exe()?;
    let (new, old) = (exe.with_extension("new"), exe.with_extension("old"));
    std::fs::write(&new, &bytes)?;
    let _ = std::fs::remove_file(&old);
    if let Err(e) = std::fs::rename(&exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(e.into());
    }
    Ok(())
}

pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
}
