use crate::downloader::Token;
use crate::i18n::trn;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

const BLOCK: usize = 1 << 20;
const FILE: &str = ".rescueforge-health.tmp";

pub struct Report {
    pub tested: u64,
    pub bad: u64,
    pub first_bad: Option<u64>,
    pub write_mbps: f64,
    pub read_mbps: f64,
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn fill(buf: &mut [u8], index: u64) {
    let mut x = index.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    for c in buf.chunks_exact_mut(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        c.copy_from_slice(&x.to_le_bytes());
    }
}

pub fn run(root: &Path, bytes: u64, cb: &dyn Fn(&str, u64, u64), tok: &Token) -> Result<Report, String> {
    let blocks = (bytes / BLOCK as u64).max(1);
    let path = root.join(FILE);
    let _clean = Cleanup(path.clone());
    let mut buf = vec![0u8; BLOCK];
    let t = Instant::now();
    {
        let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        for i in 0..blocks {
            if tok.is_set() {
                return Err(trn("cancelled").into());
            }
            fill(&mut buf, i);
            f.write_all(&buf).map_err(|e| crate::tr!("cannot_write_at_mb", i, e))?;
            cb("write", i + 1, blocks);
        }
        f.sync_all().map_err(|e| e.to_string())?;
    }
    let write_mbps = blocks as f64 / t.elapsed().as_secs_f64().max(0.001);
    let t = Instant::now();
    let mut f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut got = vec![0u8; BLOCK];
    let (mut bad, mut first_bad) = (0u64, None);
    for i in 0..blocks {
        if tok.is_set() {
            return Err(trn("cancelled").into());
        }
        fill(&mut buf, i);
        let ok = f.seek(SeekFrom::Start(i * BLOCK as u64)).is_ok() && f.read_exact(&mut got).is_ok() && got == buf;
        if !ok {
            bad += 1;
            first_bad.get_or_insert(i * BLOCK as u64);
        }
        cb("read", i + 1, blocks);
    }
    let read_mbps = blocks as f64 / t.elapsed().as_secs_f64().max(0.001);
    Ok(Report { tested: blocks * BLOCK as u64, bad, first_bad, write_mbps, read_mbps })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_folder() {
        let d = std::env::temp_dir().join(format!("rf-health-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let r = run(&d, 3 * BLOCK as u64, &|_, _, _| {}, &Token::default()).unwrap();
        assert_eq!((r.tested, r.bad, r.first_bad), (3 * BLOCK as u64, 0, None));
        assert!(!d.join(FILE).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn blocks_differ() {
        let (mut a, mut b) = (vec![0u8; 64], vec![0u8; 64]);
        fill(&mut a, 0);
        fill(&mut b, 1);
        assert_ne!(a, b);
    }
}
