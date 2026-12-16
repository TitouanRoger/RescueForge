use crate::catalog::{app_dir, Tool};
use crate::http::Http;
use regex::Regex;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const SIZE: u32 = 48;
const RETRY_AFTER: Duration = Duration::from_secs(14 * 24 * 3600);
const MAX_BYTES: usize = 2_000_000;

fn dir() -> PathBuf {
    let p = app_dir().join("icons");
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn path(id: &str) -> PathBuf {
    dir().join(format!("{id}.png"))
}

fn miss_path(id: &str) -> PathBuf {
    dir().join(format!("{id}.none"))
}

pub fn target(t: &Tool) -> Option<String> {
    if let Some(u) = t.src("icon_url") {
        return Some(u);
    }
    let u = t.open_url().or_else(|| t.src("page_url")).or_else(|| t.src("url"))?;
    let u = url::Url::parse(&u).ok()?;
    Some(format!("{}://{}/", u.scheme(), u.host_str()?))
}

pub fn wanted(t: &Tool) -> bool {
    if path(&t.id).exists() {
        return false;
    }
    match std::fs::metadata(miss_path(&t.id)).and_then(|m| m.modified()) {
        Ok(m) => SystemTime::now().duration_since(m).map(|d| d > RETRY_AFTER).unwrap_or(false),
        Err(_) => true,
    }
}

pub fn mark_missing(id: &str) {
    let _ = std::fs::write(miss_path(id), b"");
}

fn candidates(html: &str, home: &url::Url) -> Vec<String> {
    let link = Regex::new(r#"(?is)<link\b[^>]*>"#).unwrap();
    let attr = |tag: &str, name: &str| -> Option<String> {
        Regex::new(&format!(r#"(?is)\b{name}\s*=\s*(?:"([^"]*)"|'([^']*)')"#)).unwrap().captures(tag).map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string()).unwrap_or_default())
    };
    let mut scored: Vec<(i32, String)> = Vec::new();
    for m in link.find_iter(html) {
        let tag = m.as_str();
        let rel = attr(tag, "rel").unwrap_or_default().to_lowercase();
        if !rel.contains("icon") {
            continue;
        }
        let Some(href) = attr(tag, "href") else { continue };
        let Ok(u) = home.join(&href) else { continue };
        let lower = u.path().to_lowercase();
        if lower.ends_with(".svg") {
            continue;
        }
        let size = attr(tag, "sizes").and_then(|s| s.split('x').next().and_then(|n| n.trim().parse::<i32>().ok())).unwrap_or(0);
        let score = if rel.contains("apple-touch") { 1000 } else { 0 } + size.min(512);
        scored.push((score, u.to_string()));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<String> = scored.into_iter().map(|s| s.1).collect();
    if let Ok(u) = home.join("/favicon.ico") {
        out.push(u.to_string());
    }
    out.dedup();
    out.truncate(5);
    out
}

async fn download(http: &Http, url: &str) -> Option<image::DynamicImage> {
    let r = http.get(url).timeout(Duration::from_secs(15)).send().await.ok()?.error_for_status().ok()?;
    let b = r.bytes().await.ok()?;
    if b.len() > MAX_BYTES {
        return None;
    }
    let img = image::load_from_memory(&b).ok()?;
    (img.width() >= 16 && img.height() >= 16).then_some(img)
}

fn encode(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let small = img.resize(SIZE, SIZE, image::imageops::FilterType::Lanczos3);
    let mut out = Vec::new();
    small.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

pub async fn fetch(http: &Http, home_url: &str) -> Option<Vec<u8>> {
    let home = url::Url::parse(home_url).ok()?;
    if !home_url.ends_with('/') || home.path() != "/" {
        return encode(&download(http, home_url).await?);
    }
    let html = match http.get(home_url).timeout(Duration::from_secs(15)).send().await {
        Ok(r) => r.text().await.unwrap_or_default().chars().take(400_000).collect::<String>(),
        Err(_) => String::new(),
    };
    for c in candidates(&html, &home) {
        if let Some(img) = download(http, &c).await {
            return encode(&img);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_touch_icons_and_skips_svg() {
        let home = url::Url::parse("https://example.org/").unwrap();
        let html = r#"<link rel="icon" href="/a.svg"><link rel="icon" sizes="32x32" href="/b.png"><link rel="apple-touch-icon" href="c.png">"#;
        let c = candidates(html, &home);
        assert_eq!(c, vec!["https://example.org/c.png", "https://example.org/b.png", "https://example.org/favicon.ico"]);
    }
}
