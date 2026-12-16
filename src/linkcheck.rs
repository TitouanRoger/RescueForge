use crate::catalog::{app_dir, probe, resolve, Tool};
use crate::i18n::trn;
use crate::fido::{cached_url, FidoBlocked};
use crate::http::Http;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CheckResult {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub version: String,
    pub url: String,
    pub size: Option<u64>,
    pub integrity: String,
    pub gpg: String,
}

pub async fn check_tool(http: &Http, t: &Tool) -> CheckResult {
    let mut res = CheckResult { id: t.id.clone(), name: t.name.clone(), integrity: trn("none_remembered_hash").into(), ..Default::default() };
    match check_inner(http, t, &mut res).await {
        Ok(()) => {}
        Err(e) => {
            if let Some(b) = e.downcast_ref::<FidoBlocked>() {
                res.ok = true;
                res.detail = format!("⚠ {}", b.0.chars().take(160).collect::<String>());
                res.integrity = "—".into();
            } else {
                res.detail = e.to_string().chars().take(200).collect();
            }
        }
    }
    res
}

async fn check_inner(http: &Http, t: &Tool, res: &mut CheckResult) -> anyhow::Result<()> {
    let typ = t.src_type();
    if typ == "fido" && !cfg!(windows) {
        res.ok = true;
        res.detail = trn("skipped_fido_requires_windows").into();
        res.integrity = "—".into();
        return Ok(());
    }
    if typ == "fido" && cached_url(&t.source, &app_dir()).is_none() {
        res.ok = true;
        res.integrity = "—".into();
        res.detail = trn("not_checked_microsoft_limits_automated").into();
        return Ok(());
    }
    let rel = resolve(http, t).await?;
    res.version = rel.version.clone();
    res.url = if rel.url.is_empty() { rel.page_url.clone() } else { rel.url.clone() };
    res.size = rel.size;
    if rel.manual {
        let code = match http.get(&rel.page_url).send().await {
            Ok(r) => r.status().as_u16(),
            Err(_) => 0,
        };
        res.ok = true;
        res.integrity = "—".into();
        res.detail = crate::tr!(
            "{} · téléchargement manuel",
            if code > 0 && code < 400 { trn("page_reachable").to_string() } else { crate::tr!("page_could_not_be_checked", if code == 0 { "erreur".to_string() } else { code.to_string() }) }
        );
        return Ok(());
    }
    let (headers, size) = probe(http, &rel.url, &rel.alt).await?;
    if headers.get("content-type").and_then(|v| v.to_str().ok()).map(|c| c.contains("text/html")).unwrap_or(false) {
        res.detail = trn("the_target_returns_an_html").into();
        return Ok(());
    }
    if let Some(s) = size {
        if s < 50_000 {
            res.detail = crate::tr!("suspicious_file_bytes", s);
            return Ok(());
        }
    }
    res.size = size.or(rel.size);
    if rel.sha256.is_some() {
        res.integrity = "SHA256".into();
    } else if rel.md5.is_some() {
        res.integrity = "MD5".into();
    }
    if let Some((st, d)) = &rel.gpg {
        res.gpg = format!("{} — {}", st, d);
        if st == "bad" {
            res.detail = trn("invalid_gpg_signature_2").into();
            return Ok(());
        }
    }
    res.ok = true;
    res.detail = trn("valid_link").into();
    Ok(())
}

pub async fn check_all(http: &Http, tools: &[Tool]) -> Vec<CheckResult> {
    let sem = Arc::new(tokio::sync::Semaphore::new(6));
    let futs = tools.iter().map(|t| {
        let sem = sem.clone();
        async move {
            let _p = sem.acquire().await.unwrap();
            check_tool(http, t).await
        }
    });
    futures_util::future::join_all(futs).await
}
