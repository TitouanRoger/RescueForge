use crate::catalog::{norm_version, vkey, Release, Tool};
use crate::i18n::trn;
use crate::downloader::{DlError, Token};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

pub const MARGIN: u64 = 64 << 20;
const SKIP: [&str; 5] = [".rescueforge", "system volume information", "$recycle.bin", "ventoy", ".trash-1000"];
const MAXDEPTH: usize = 4;

fn t() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Rec {
    pub file: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default = "t")]
    pub verified: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

#[derive(Default)]
struct Inner {
    data: BTreeMap<String, Rec>,
    isos: Option<Vec<PathBuf>>,
}

pub struct UsbState {
    pub root: PathBuf,
    pub iso: PathBuf,
    file: PathBuf,
    inner: Mutex<Inner>,
    pub install_lock: Mutex<()>,
}

impl UsbState {
    pub fn new(root: &str, iso_dir: &str) -> UsbState {
        let root = PathBuf::from(root);
        let u = UsbState { iso: root.join(iso_dir), file: root.join(".rescueforge").join("state.json"), root, inner: Mutex::new(Inner::default()), install_lock: Mutex::new(()) };
        u.reload();
        u
    }

    pub fn reload(&self) {
        let d = std::fs::read_to_string(&self.file).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
        self.inner.lock().unwrap().data = d;
    }

    pub fn save(&self) {
        let g = self.inner.lock().unwrap();
        let _ = std::fs::create_dir_all(self.file.parent().unwrap());
        if let Ok(t) = serde_json::to_string_pretty(&g.data) {
            let _ = std::fs::write(&self.file, t);
        }
    }

    pub fn record(&self, id: &str) -> Option<Rec> {
        self.inner.lock().unwrap().data.get(id).cloned()
    }
    pub fn set_record(&self, id: &str, r: Rec) {
        self.inner.lock().unwrap().data.insert(id.to_string(), r);
    }
    pub fn remove_record(&self, id: &str) {
        self.inner.lock().unwrap().data.remove(id);
    }
    pub fn records(&self) -> Vec<(String, Rec)> {
        self.inner.lock().unwrap().data.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }
    pub fn isos(&self) -> Vec<PathBuf> {
        if let Some(v) = &self.inner.lock().unwrap().isos {
            return v.clone();
        }
        let mut res = Vec::new();
        walk(&self.root, 0, &mut res);
        self.inner.lock().unwrap().isos = Some(res.clone());
        res
    }

    pub fn refresh(&self) {
        self.inner.lock().unwrap().isos = None;
    }

    pub fn path_of(&self, rec: &Rec) -> Option<PathBuf> {
        [&self.root, &self.iso].iter().map(|b| b.join(&rec.file)).find(|p| p.is_file())
    }

    pub fn local_info(&self, tool: &Tool) -> Option<Rec> {
        if let Some(rec) = self.record(&tool.id) {
            if self.path_of(&rec).is_some() {
                return Some(rec);
            }
        }
        let rx = tool.local_rx()?;
        let mut best: Option<Rec> = None;
        for p in self.isos() {
            let name = p.file_name()?.to_string_lossy().into_owned();
            if let Some(m) = rx.search(&name) {
                let v = m.name("v").filter(|s| !s.is_empty()).unwrap_or("?").to_string();
                if best.as_ref().map(|b| vkey(&v) > vkey(&b.version)).unwrap_or(true) {
                    let rel = p.strip_prefix(&self.root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                    best = Some(Rec { file: rel, version: v, size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0), ..Default::default() });
                }
            }
        }
        best
    }
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        match e.file_type() {
            Ok(ft) if ft.is_dir() => {
                if depth + 1 < MAXDEPTH && !SKIP.contains(&name.to_lowercase().as_str()) {
                    walk(&p, depth + 1, out);
                }
            }
            Ok(ft) if ft.is_file() => {
                if name.to_lowercase().ends_with(".iso") {
                    out.push(p);
                }
            }
            _ => {}
        }
    }
}

pub fn status(local: Option<&Rec>, rel: Option<&Release>) -> &'static str {
    let Some(rel) = rel else { return "?" };
    if rel.manual {
        return "Manuel";
    }
    let Some(local) = local else { return "Absent" };
    if norm_version(&local.version) == norm_version(&rel.version) {
        "À jour"
    } else {
        "Mise à jour"
    }
}

#[allow(clippy::too_many_arguments)]
pub fn install(src: &Path, usb: &UsbState, tool: &Tool, rel: &Release, sha: &str, verified: bool, cb: &dyn Fn(u64, u64, f64), cancel: &Token, log: &dyn Fn(String)) -> Result<(), InstallError> {
    let _g = usb.install_lock.lock().unwrap();
    usb.reload();
    usb.refresh();
    let old = usb.local_info(tool);
    let mut old_path = old.as_ref().and_then(|o| usb.path_of(o));
    let dest_dir = old_path.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_else(|| usb.iso.clone());
    std::fs::create_dir_all(&dest_dir).map_err(io)?;
    let dest = dest_dir.join(&rel.iso_name);
    let tmp = dest.with_file_name(format!("{}.rftmp", rel.iso_name));
    let size = std::fs::metadata(src).map_err(io)?.len();
    let reclaim = old_path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
    let free = fs_free(&usb.root);
    if free + reclaim < size + MARGIN {
        return Err(InstallError::Other(crate::tr!("not_enough_space_on_the_2", format!("{:.1}", free as f64 / 1e9), format!("{:.1}", size as f64 / 1e9))));
    }
    if free < size + MARGIN {
        if let Some(op) = old_path.clone() {
            if op != dest {
                log(crate::tr!("low_space_old_iso_deleted", tool.name));
                std::fs::remove_file(&op).map_err(io)?;
                old_path = None;
            }
        }
    }
    let copy = || -> Result<(), InstallError> {
        let (mut fi, mut fo) = (std::fs::File::open(src).map_err(io)?, std::fs::File::create(&tmp).map_err(io)?);
        let (mut done, t0) = (0u64, Instant::now());
        let mut buf = vec![0u8; 4 << 20];
        let mut last = Instant::now();
        loop {
            let n = fi.read(&mut buf).map_err(io)?;
            if n == 0 {
                break;
            }
            if cancel.is_set() {
                return Err(InstallError::Cancelled);
            }
            fo.write_all(&buf[..n]).map_err(io)?;
            done += n as u64;
            if last.elapsed().as_millis() >= 150 {
                last = Instant::now();
                cb(done, size, done as f64 / t0.elapsed().as_secs_f64().max(1e-6));
            }
        }
        cb(done, size, done as f64 / t0.elapsed().as_secs_f64().max(1e-6));
        fo.flush().map_err(io)?;
        fo.sync_all().map_err(io)?;
        drop(fo);
        std::fs::rename(&tmp, &dest).map_err(io)?;
        Ok(())
    };
    let r = copy();
    let _ = std::fs::remove_file(&tmp);
    r?;
    if let Some(op) = old_path {
        if op != dest && op.exists() {
            let _ = std::fs::remove_file(&op);
            log(crate::tr!("old_iso_deleted", tool.name, op.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        }
    }
    let relpath = dest.strip_prefix(&usb.root).unwrap_or(&dest).to_string_lossy().replace('\\', "/");
    usb.set_record(
        &tool.id,
        Rec { file: relpath, version: rel.version.clone(), sha256: Some(sha.to_string()), verified, size, date: Some(chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()) },
    );
    usb.save();
    usb.refresh();
    Ok(())
}

pub fn fs_free(p: &Path) -> u64 {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks.list().iter().filter(|d| p.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len()).map(|d| d.available_space()).unwrap_or(u64::MAX)
}

#[derive(Debug)]
pub enum InstallError {
    Cancelled,
    Other(String),
}
impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Cancelled => write!(f, "{}", trn("cancelled")),
            InstallError::Other(m) => write!(f, "{}", m),
        }
    }
}
impl std::error::Error for InstallError {}
fn io(e: std::io::Error) -> InstallError {
    InstallError::Other(e.to_string())
}
impl From<DlError> for InstallError {
    fn from(e: DlError) -> Self {
        match e {
            DlError::Cancelled => InstallError::Cancelled,
            o => InstallError::Other(o.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::load_catalog;

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-sync-{}-{}", n, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn detects_and_installs() {
        let (_, tools) = load_catalog(None).unwrap();
        let tool = tools.iter().find(|t| t.id == "gparted-live").unwrap();
        let usb_dir = tmpdir("usb");
        std::fs::create_dir_all(usb_dir.join("ISO")).unwrap();
        std::fs::write(usb_dir.join("ISO/gparted-live-1.5.0-1-amd64.iso"), b"old").unwrap();
        let usb = UsbState::new(usb_dir.to_str().unwrap(), "ISO");
        let loc = usb.local_info(tool).unwrap();
        assert_eq!(loc.version, "1.5.0-1");

        let src = usb_dir.join("new.bin");
        std::fs::write(&src, b"new content").unwrap();
        let rel = Release::new("1.6.0-2", "http://x", "gparted-live-1.6.0-2-amd64.iso", "gparted-live-1.6.0-2-amd64.iso");
        install(&src, &usb, tool, &rel, "abc", true, &|_, _, _| {}, &Token::default(), &|_| {}).unwrap();
        assert!(!usb_dir.join("ISO/gparted-live-1.5.0-1-amd64.iso").exists(), "ancien ISO supprimé");
        assert_eq!(std::fs::read(usb_dir.join("ISO/gparted-live-1.6.0-2-amd64.iso")).unwrap(), b"new content");
        let usb2 = UsbState::new(usb_dir.to_str().unwrap(), "ISO");
        let r = usb2.local_info(tool).unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_deref(), r.verified), ("1.6.0-2", Some("abc"), true));
        assert_eq!(status(Some(&r), Some(&rel)), "À jour");
        let _ = std::fs::remove_dir_all(usb_dir);
    }
}
