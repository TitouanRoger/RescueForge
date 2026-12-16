use crate::http::Http;
use crate::i18n::trn;
use crate::mirrors::mirror_urls;
use futures_util::StreamExt;
use md5::Md5;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

#[derive(Clone, Default)]
pub struct Token(pub Vec<Arc<AtomicBool>>);

impl Token {
    pub fn new(events: Vec<Arc<AtomicBool>>) -> Token {
        Token(events)
    }
    pub fn is_set(&self) -> bool {
        self.0.iter().any(|e| e.load(Ordering::Relaxed))
    }
}

#[derive(Debug)]
pub enum DlError {
    Cancelled,
    NotAFile(String),
    Status(u16, String),
    Transport(String),
    Io(String),
}

impl std::fmt::Display for DlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DlError::Cancelled => write!(f, "{}", trn("cancelled")),
            DlError::NotAFile(m) => write!(f, "{}", m),
            DlError::Status(c, u) => write!(f, "{}", crate::tr!("http_on", c, u)),
            DlError::Transport(m) => write!(f, "{}", m),
            DlError::Io(m) => write!(f, "{}", m),
        }
    }
}
impl std::error::Error for DlError {}

pub type Progress = Arc<dyn Fn(u64, u64, f64) + Send + Sync>;

static LIMIT_BPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static NEXT_SLOT: std::sync::OnceLock<tokio::sync::Mutex<Instant>> = std::sync::OnceLock::new();

pub fn set_limit_mbps(mbps: f64) {
    let bps = if mbps > 0.0 { (mbps * 1_000_000.0 / 8.0) as u64 } else { 0 };
    LIMIT_BPS.store(bps, std::sync::atomic::Ordering::Relaxed);
}

async fn throttle(n: usize) {
    let bps = LIMIT_BPS.load(std::sync::atomic::Ordering::Relaxed);
    if bps == 0 {
        return;
    }
    let slot = NEXT_SLOT.get_or_init(|| tokio::sync::Mutex::new(Instant::now()));
    let wait_until = {
        let mut next = slot.lock().await;
        let now = Instant::now();
        let start = if *next > now { *next } else { now };
        *next = start + Duration::from_secs_f64(n as f64 / bps as f64);
        start
    };
    let now = Instant::now();
    if wait_until > now {
        tokio::time::sleep(wait_until - now).await;
    }
}

pub async fn download(http: &Http, url: &str, part: &Path, cb: &Progress, cancel: &Token, alt: &[String]) -> Result<(), DlError> {
    download_retries(http, url, part, cb, cancel, alt, 6).await
}

pub async fn download_retries(http: &Http, url: &str, part: &Path, cb: &Progress, cancel: &Token, alt: &[String], retries: u32) -> Result<(), DlError> {
    let mut cands: Vec<String> = Vec::new();
    for u in mirror_urls(url).into_iter().chain(alt.iter().flat_map(|a| mirror_urls(a))) {
        if !cands.contains(&u) {
            cands.push(u);
        }
    }
    let (mut ci, mut attempt) = (0usize, 0u32);
    loop {
        match once(http, &cands[ci], part, cb, cancel).await {
            Ok(()) => return Ok(()),
            Err(DlError::Cancelled) => return Err(DlError::Cancelled),
            Err(e @ DlError::NotAFile(_)) => {
                if ci + 1 < cands.len() {
                    ci += 1;
                    continue;
                }
                return Err(e);
            }
            Err(DlError::Status(code, u)) if code < 500 => {
                if matches!(code, 403 | 404 | 429) && ci + 1 < cands.len() {
                    ci += 1;
                    continue;
                }
                return Err(DlError::Status(code, u));
            }
            Err(e) => {
                attempt += 1;
                if attempt > retries {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs((1u64 << attempt.min(6)).min(30))).await;
            }
        }
    }
}

async fn once(http: &Http, url: &str, part: &Path, cb: &Progress, cancel: &Token) -> Result<(), DlError> {
    let mut pos = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut rb = http.get(url).header("Accept-Encoding", "identity");
    if pos > 0 {
        rb = rb.header("Range", format!("bytes={}-", pos));
    }
    let r = rb.send().await.map_err(|e| DlError::Transport(e.to_string()))?;
    let st = r.status().as_u16();
    if st == 416 {
        cb(pos, pos, 0.0);
        return Ok(());
    }
    if st >= 400 {
        return Err(DlError::Status(st, url.to_string()));
    }
    let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if ct.contains("text/html") {
        return Err(DlError::NotAFile(crate::tr!("html_page_received_instead_of", url)));
    }
    let (total, append);
    if st == 206 {
        let cr = r.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or("");
        let tail = cr.rsplit('/').next().unwrap_or("");
        total = tail.parse::<u64>().unwrap_or(0);
        append = true;
    } else {
        pos = 0;
        total = r.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
        append = false;
    }
    let file = tokio::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(part).await.map_err(|e| DlError::Io(e.to_string()))?;
    let mut f = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let mut done = pos;
    let mut win: VecDeque<(Instant, u64)> = VecDeque::new();
    win.push_back((Instant::now(), done));
    let mut last_cb = Instant::now() - Duration::from_secs(1);
    let mut stream = r.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if cancel.is_set() {
            let _ = f.flush().await;
            return Err(DlError::Cancelled);
        }
        let chunk = chunk.map_err(|e| DlError::Transport(e.to_string()))?;
        f.write_all(&chunk).await.map_err(|e| DlError::Io(e.to_string()))?;
        done += chunk.len() as u64;
        throttle(chunk.len()).await;
        let now = Instant::now();
        win.push_back((now, done));
        while now.duration_since(win[0].0) > Duration::from_secs(3) {
            win.pop_front();
        }
        if now.duration_since(last_cb) >= Duration::from_millis(150) {
            last_cb = now;
            let dt = now.duration_since(win[0].0).as_secs_f64().max(1e-6);
            cb(done, total, (done - win[0].1) as f64 / dt);
        }
    }
    f.flush().await.map_err(|e| DlError::Io(e.to_string()))?;
    let t = if total == 0 { done } else { total };
    cb(done, t, 0.0);
    Ok(())
}

pub fn sha256_file(path: &Path, cb: &dyn Fn(u64, u64), cancel: &Token) -> Result<String, DlError> {
    let size = std::fs::metadata(path).map_err(|e| DlError::Io(e.to_string()))?.len();
    let mut f = std::fs::File::open(path).map_err(|e| DlError::Io(e.to_string()))?;
    let (mut h, mut d) = (Sha256::new(), 0u64);
    let mut buf = vec![0u8; 4 << 20];
    let mut last = Instant::now();
    loop {
        let n = f.read(&mut buf).map_err(|e| DlError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        if cancel.is_set() {
            return Err(DlError::Cancelled);
        }
        h.update(&buf[..n]);
        d += n as u64;
        if last.elapsed() >= Duration::from_millis(150) {
            last = Instant::now();
            cb(d, size);
        }
    }
    cb(d, size);
    Ok(hex::encode(h.finalize()))
}

pub fn md5_file(path: &Path, cancel: &Token) -> Result<String, DlError> {
    let mut f = std::fs::File::open(path).map_err(|e| DlError::Io(e.to_string()))?;
    let mut h = Md5::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| DlError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        if cancel.is_set() {
            return Err(DlError::Cancelled);
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hashes() {
        let p = std::env::temp_dir().join(format!("rf-hash-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        let t = Token::default();
        assert_eq!(sha256_file(&p, &|_, _| {}, &t).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(md5_file(&p, &t).unwrap(), "900150983cd24fb0d6963f7d28e17f72");
        let c = Token::new(vec![Arc::new(AtomicBool::new(true))]);
        assert!(matches!(sha256_file(&p, &|_, _| {}, &c), Err(DlError::Cancelled)));
        let _ = std::fs::remove_file(p);
    }
}
