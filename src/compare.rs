use crate::downloader::Token;
use crate::i18n::trn;
use crate::sync::UsbState;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Diff {
    OnlySrc,
    OnlyDst,
    Size,
    Same,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub rel: String,
    pub src: Option<u64>,
    pub dst: Option<u64>,
    pub diff: Diff,
}

fn listing(root: &str, iso_dir: &str) -> BTreeMap<String, u64> {
    let usb = UsbState::new(root, iso_dir);
    usb.isos()
        .into_iter()
        .filter_map(|p| {
            let rel = p.strip_prefix(&usb.root).ok()?.to_string_lossy().replace('\\', "/");
            Some((rel, std::fs::metadata(&p).ok()?.len()))
        })
        .collect()
}

pub fn scan(src: &str, dst: &str, iso_dir: &str) -> Vec<Entry> {
    let (a, b) = (listing(src, iso_dir), listing(dst, iso_dir));
    let mut names: Vec<&String> = a.keys().chain(b.keys()).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|n| {
            let (s, d) = (a.get(n).copied(), b.get(n).copied());
            let diff = match (s, d) {
                (Some(_), None) => Diff::OnlySrc,
                (None, Some(_)) => Diff::OnlyDst,
                (Some(x), Some(y)) if x != y => Diff::Size,
                _ => Diff::Same,
            };
            Entry { rel: n.clone(), src: s, dst: d, diff }
        })
        .collect()
}

pub fn to_copy(entries: &[Entry]) -> Vec<&Entry> {
    entries.iter().filter(|e| matches!(e.diff, Diff::OnlySrc | Diff::Size)).collect()
}

pub fn needed(entries: &[Entry], delete_extra: bool) -> (u64, u64) {
    let copy: u64 = to_copy(entries).iter().filter_map(|e| e.src).sum();
    let freed: u64 = entries
        .iter()
        .map(|e| match e.diff {
            Diff::Size => e.dst.unwrap_or(0),
            Diff::OnlyDst if delete_extra => e.dst.unwrap_or(0),
            _ => 0,
        })
        .sum();
    (copy, freed)
}

pub fn copy_atomic(src: &Path, dst: &Path, base: u64, total: u64, cb: &dyn Fn(u64, u64), tok: &Token) -> Result<(), String> {
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = PathBuf::from(format!("{}.rftmp", dst.display()));
    let r = (|| -> Result<(), String> {
        let mut i = std::fs::File::open(src).map_err(|e| crate::tr!("txt", src.display(), e))?;
        let mut o = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 4 << 20];
        let mut done = base;
        loop {
            if tok.is_set() {
                return Err(trn("cancelled").into());
            }
            let n = i.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            o.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            cb(done, total);
        }
        o.sync_all().map_err(|e| e.to_string())
    })();
    match r {
        Ok(()) => std::fs::rename(&tmp, dst).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

pub fn sync(src: &str, dst: &str, iso_dir: &str, entries: &[Entry], delete_extra: bool, cb: &dyn Fn(&str, u64, u64), tok: &Token) -> Result<(usize, usize), String> {
    let list = to_copy(entries);
    let total: u64 = list.iter().filter_map(|e| e.src).sum::<u64>().max(1);
    let mut base = 0u64;
    for e in &list {
        let name = e.rel.rsplit('/').next().unwrap_or(&e.rel).to_string();
        copy_atomic(&Path::new(src).join(&e.rel), &Path::new(dst).join(&e.rel), base, total, &|d, t| cb(&name, d, t), tok)?;
        base += e.src.unwrap_or(0);
    }
    let mut removed = 0;
    if delete_extra {
        for e in entries.iter().filter(|e| e.diff == Diff::OnlyDst) {
            if std::fs::remove_file(Path::new(dst).join(&e.rel)).is_ok() {
                removed += 1;
            }
        }
    }
    let (a, b) = (UsbState::new(src, iso_dir), UsbState::new(dst, iso_dir));
    for (id, rec) in a.records() {
        if b.path_of(&rec).is_some() && b.record(&id).map(|r| r.sha256 != rec.sha256).unwrap_or(true) {
            b.set_record(&id, rec);
        }
    }
    for (id, rec) in b.records() {
        if b.path_of(&rec).is_none() {
            b.remove_record(&id);
        }
    }
    b.save();
    Ok((list.len(), removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_sync() {
        let base = std::env::temp_dir().join(format!("rf-cmp-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("ISO")).unwrap();
        std::fs::create_dir_all(b.join("ISO")).unwrap();
        std::fs::write(a.join("ISO/x.iso"), vec![1u8; 100]).unwrap();
        std::fs::write(a.join("ISO/y.iso"), vec![1u8; 50]).unwrap();
        std::fs::write(b.join("ISO/y.iso"), vec![1u8; 10]).unwrap();
        std::fs::write(b.join("ISO/z.iso"), vec![1u8; 5]).unwrap();
        let (sa, sb) = (a.to_str().unwrap(), b.to_str().unwrap());
        let e = scan(sa, sb, "ISO");
        let kinds: Vec<Diff> = e.iter().map(|x| x.diff).collect();
        assert_eq!(kinds, vec![Diff::OnlySrc, Diff::Size, Diff::OnlyDst]);
        assert_eq!(needed(&e, true), (150, 15));
        assert_eq!(sync(sa, sb, "ISO", &e, true, &|_, _, _| {}, &Token::default()).unwrap(), (2, 1));
        assert!(scan(sa, sb, "ISO").iter().all(|x| x.diff == Diff::Same));
        assert!(!b.join("ISO/z.iso").exists());
        let _ = std::fs::remove_dir_all(base);
    }
}
