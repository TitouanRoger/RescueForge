use crate::compare::Entry;
use crate::i18n::trn;
use crate::catalog::{app_dir, fetch_hash, resolve, Release, Tool};
use crate::downloader::{download, md5_file, sha256_file, DlError, Progress, Token};
use crate::http::Http;
use crate::linkcheck::{check_all, check_tool, CheckResult};
use crate::sync::{install, InstallError, UsbState};
use crate::usb::Drive;
use crate::ventoy::{ensure_ventoy, installed_version, latest_version, run_ventoy, VentoyOpts};
use crate::{rufus, wipe};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Event {
    Log(String),
    Checked(String, Result<Release, String>),
    Progress { id: String, done: u64, total: u64, speed: f64, phase: String },
    Finished(String, bool, String),
    Verified(String, String, String),
    Tested(CheckResult),
    LinkReport(Vec<CheckResult>),
    VentoyVersions(String, String, String),
    RufusVersions(String, String),
    Fetched(String, String),
    Busy(bool),
    AppUpdate(crate::selfupdate::Info),
    SelfUpdated(Result<(), String>),
    Task { title: String, text: String, done: u64, total: u64 },
    TaskDone { title: String, text: String, error: bool, refresh: bool },
    Community(Result<Vec<Tool>, String>),
    Icons(Vec<String>),
}

#[derive(Clone)]
pub struct Tx {
    tx: mpsc::Sender<Event>,
    ctx: eframe::egui::Context,
}

impl Tx {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }
    pub fn log(&self, m: impl Into<String>) {
        self.send(Event::Log(m.into()));
    }
}

enum EngErr {
    Cancelled,
    Msg(String),
}
impl From<DlError> for EngErr {
    fn from(e: DlError) -> Self {
        match e {
            DlError::Cancelled => EngErr::Cancelled,
            o => EngErr::Msg(o.to_string()),
        }
    }
}
impl From<InstallError> for EngErr {
    fn from(e: InstallError) -> Self {
        match e {
            InstallError::Cancelled => EngErr::Cancelled,
            InstallError::Other(m) => EngErr::Msg(m),
        }
    }
}
impl From<anyhow::Error> for EngErr {
    fn from(e: anyhow::Error) -> Self {
        EngErr::Msg(e.to_string())
    }
}
impl From<std::io::Error> for EngErr {
    fn from(e: std::io::Error) -> Self {
        EngErr::Msg(e.to_string())
    }
}
fn msg<T: std::fmt::Display>(m: T) -> EngErr {
    EngErr::Msg(m.to_string())
}

struct Inner {
    rt: tokio::runtime::Runtime,
    http: Http,
    tx: Tx,
    cancel: Arc<AtomicBool>,
    tev: Mutex<HashMap<String, Arc<AtomicBool>>>,
    usbs: Mutex<HashMap<String, Arc<UsbState>>>,
    sem: Arc<tokio::sync::Semaphore>,
    permits: AtomicUsize,
    n: AtomicUsize,
    gate: Mutex<()>,
    vt_latest: Mutex<(String, Option<Instant>)>,
}

#[derive(Clone)]
pub struct Engine {
    i: Arc<Inner>,
}

struct EndGuard(Engine);
impl Drop for EndGuard {
    fn drop(&mut self) {
        let i = &self.0.i;
        let _g = i.gate.lock().unwrap();
        if i.n.fetch_sub(1, Ordering::SeqCst) == 1 {
            i.tx.send(Event::Busy(false));
        }
    }
}

fn emitter(tx: &Tx, id: &str, phase: &str) -> Progress {
    let (tx, id, phase) = (tx.clone(), id.to_string(), phase.to_string());
    Arc::new(move |done, total, speed| tx.send(Event::Progress { id: id.clone(), done, total, speed, phase: phase.clone() }))
}

impl Engine {
    pub fn new(parallel: usize, ctx: eframe::egui::Context) -> (Engine, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(4).thread_name("rescueforge-net").build().expect("runtime tokio");
        let i = Inner {
            rt,
            http: Http::new(),
            tx: Tx { tx, ctx },
            cancel: Arc::new(AtomicBool::new(false)),
            tev: Mutex::new(HashMap::new()),
            usbs: Mutex::new(HashMap::new()),
            sem: Arc::new(tokio::sync::Semaphore::new(parallel.max(1))),
            permits: AtomicUsize::new(parallel.max(1)),
            n: AtomicUsize::new(0),
            gate: Mutex::new(()),
            vt_latest: Mutex::new((String::new(), None)),
        };
        (Engine { i: Arc::new(i) }, rx)
    }

    pub fn set_parallel(&self, n: usize) {
        let n = n.max(1);
        let cur = self.i.permits.swap(n, Ordering::SeqCst);
        if n > cur {
            self.i.sem.add_permits(n - cur);
        } else if n < cur {
            self.i.sem.forget_permits(cur - n);
        }
    }

    pub fn cancel_all(&self) {
        self.i.cancel.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelling(&self) -> bool {
        self.i.cancel.load(Ordering::SeqCst)
    }
    pub fn pending(&self) -> usize {
        self.i.n.load(Ordering::SeqCst)
    }

    pub fn tev(&self, id: &str) -> Arc<AtomicBool> {
        self.i.tev.lock().unwrap().entry(id.to_string()).or_default().clone()
    }
    pub fn pause(&self, id: &str) {
        self.tev(id).store(true, Ordering::SeqCst);
    }

    pub fn usb(&self, root: &str, iso_dir: &str) -> Arc<UsbState> {
        self.i.usbs.lock().unwrap().entry(format!("{}|{}", root, iso_dir)).or_insert_with(|| Arc::new(UsbState::new(root, iso_dir))).clone()
    }

    fn run<F: Future<Output = ()> + Send + 'static>(&self, f: F) {
        {
            let _g = self.i.gate.lock().unwrap();
            if self.i.n.load(Ordering::SeqCst) == 0 {
                self.i.cancel.store(false, Ordering::SeqCst);
            }
            if self.i.n.fetch_add(1, Ordering::SeqCst) == 0 {
                self.i.tx.send(Event::Busy(true));
            }
        }
        let guard = EndGuard(self.clone());
        self.i.rt.spawn(async move {
            let _g = guard;
            f.await;
        });
    }

    fn spawn<F: Future<Output = ()> + Send + 'static>(&self, f: F) {
        self.i.rt.spawn(f);
    }

    pub fn check(&self, tools: Vec<Tool>) {
        let e = self.clone();
        self.run(async move {
            let futs = tools.iter().map(|t| {
                let e = e.clone();
                async move {
                    let r = resolve(&e.i.http, t).await.map_err(|er| er.to_string());
                    e.i.tx.send(Event::Checked(t.id.clone(), r));
                }
            });
            futures_util::future::join_all(futs).await;
        });
    }

    pub fn linkcheck(&self, tools: Vec<Tool>) {
        let e = self.clone();
        self.run(async move {
            let r = check_all(&e.i.http, &tools).await;
            e.i.tx.send(Event::LinkReport(r));
        });
    }

    pub fn test_tool(&self, tool: Tool) {
        let e = self.clone();
        self.run(async move {
            let r = check_tool(&e.i.http, &tool).await;
            e.i.tx.send(Event::Tested(r));
        });
    }

    async fn get_verified(&self, tool: &Tool, mut rel: Release, tok: &Token, pid: &str, allow_tofu: bool, gpg_required: bool) -> Result<(PathBuf, String, bool, Release), EngErr> {
        let (http, tx) = (&self.i.http, &self.i.tx);
        if tool.src_type() == "fido" {
            rel = resolve(http, tool).await?;
        }
        let ctype = tool.checksum.get("type").and_then(|t| t.as_str()).unwrap_or("none").to_string();
        if !rel.has_hash() && (ctype == "sums_file" || ctype == "sidecar") {
            tx.log(crate::tr!("fetching_the_checksum_retry", tool.name));
            if let Ok(Ok(h)) = tokio::time::timeout(Duration::from_secs(60), fetch_hash(http, &tool.checksum, &mut rel)).await {
                rel.sha256 = h;
            }
        }
        if let Some((st, d)) = rel.gpg.clone() {
            match st.as_str() {
                "bad" => return Err(msg(crate::tr!("invalid_gpg_signature_download_refused", d))),
                "ok" => tx.log(crate::tr!("gpg_signature_of_the_checksums", tool.name, &d[d.len().saturating_sub(16)..])),
                _ if gpg_required => return Err(msg(crate::tr!("gpg_signature_could_not_be", d))),
                _ => tx.log(crate::tr!("gpg_signature_could_not_be_2", tool.name, d)),
            }
        }
        if !rel.has_hash() && !allow_tofu {
            return Err(msg(trn("no_official_hash_enable_the")));
        }
        let cache = app_dir().join("cache");
        std::fs::create_dir_all(&cache)?;
        let part = cache.join(format!("{}.part", rel.filename));
        tx.log(crate::tr!("downloading_auto_resume_if_interrupted", tool.name, rel.version));
        let mut digest = String::new();
        let mut kind: Option<&str> = None;
        for attempt in 1..=2 {
            download(http, &rel.url, &part, &emitter(tx, pid, "Téléchargement"), tok, &rel.alt).await?;
            tx.log(crate::tr!("verifying_integrity", tool.name));
            let vcb = emitter(tx, pid, "Vérification");
            let (p2, t2) = (part.clone(), tok.clone());
            digest = tokio::task::spawn_blocking(move || sha256_file(&p2, &|d, t| vcb(d, t, 0.0), &t2)).await.map_err(msg)??;
            let good;
            if let Some(s) = &rel.sha256 {
                (good, kind) = (digest == *s, Some("SHA256"));
            } else if let Some(m) = rel.md5.clone() {
                let (p2, t2) = (part.clone(), tok.clone());
                let got = tokio::task::spawn_blocking(move || md5_file(&p2, &t2)).await.map_err(msg)??;
                (good, kind) = (got == m, Some("MD5"));
            } else {
                (good, kind) = (true, None);
            }
            if good {
                break;
            }
            let _ = std::fs::remove_file(&part);
            tx.log(crate::tr!("differs_from_the_official_value", tool.name, kind.unwrap_or("")));
            if attempt == 2 {
                return Err(msg(crate::tr!("invalid_after_2_attempts_file", kind.unwrap_or(""))));
            }
        }
        let verified = kind.is_some();
        tx.log(match kind {
            Some(k) => format!("[{}] {} OK ✔", tool.name, k),
            None => crate::tr!("no_official_hash_sha256_remembered", tool.name, &digest[..16]),
        });
        let mut src = part.clone();
        if rel.archive.as_deref() == Some("zip") {
            src = cache.join(&rel.iso_name);
            let (z, d) = (part.clone(), src.clone());
            tokio::task::spawn_blocking(move || extract_iso(&z, &d)).await.map_err(msg)??;
            let _ = std::fs::remove_file(&part);
        }
        Ok((src, digest, verified, rel))
    }

    pub fn update(&self, items: Vec<(Tool, Release)>, root: String, iso_dir: String, allow_tofu: bool, gpg_required: bool) {
        for (t, _) in &items {
            self.tev(&t.id).store(false, Ordering::SeqCst);
        }
        let e = self.clone();
        self.run(async move {
            let usb = e.usb(&root, &iso_dir);
            for (t, _) in &items {
                e.i.tx.send(Event::Progress { id: t.id.clone(), done: 0, total: 0, speed: 0.0, phase: "En attente".into() });
            }
            let futs = items.into_iter().map(|(t, r)| {
                let (e, usb) = (e.clone(), usb.clone());
                async move { e.process(t, r, usb, allow_tofu, gpg_required).await }
            });
            futures_util::future::join_all(futs).await;
        });
    }

    async fn process(&self, tool: Tool, rel: Release, usb: Arc<UsbState>, allow_tofu: bool, gpg_required: bool) {
        let tok = Token::new(vec![self.i.cancel.clone(), self.tev(&tool.id)]);
        let tx = self.i.tx.clone();
        let res: Result<(), EngErr> = async {
            let _permit = self.i.sem.acquire().await.map_err(msg)?;
            if tok.is_set() {
                return Err(EngErr::Cancelled);
            }
            let (src, digest, verified, rel) = self.get_verified(&tool, rel, &tok, &tool.id, allow_tofu, gpg_required).await?;
            tx.log(crate::tr!("copying_to_the_drive", tool.name));
            let (tool2, tok2, tx2, src2, id) = (tool.clone(), tok.clone(), tx.clone(), src.clone(), tool.id.clone());
            let cp = emitter(&tx, &id, "Copie");
            tokio::task::spawn_blocking(move || install(&src2, &usb, &tool2, &rel, &digest, verified, &*cp, &tok2, &|m| tx2.log(m))).await.map_err(msg)??;
            let _ = std::fs::remove_file(&src);
            Ok(())
        }
        .await;
        match res {
            Ok(()) => tx.send(Event::Finished(tool.id.clone(), true, "OK".into())),
            Err(EngErr::Cancelled) => tx.send(Event::Finished(tool.id.clone(), false, trn("cancelled_can_be_resumed").into())),
            Err(EngErr::Msg(m)) => tx.send(Event::Finished(tool.id.clone(), false, m)),
        }
    }

    pub fn fetch_iso(&self, tool: Tool, rel: Release, allow_tofu: bool, gpg_required: bool) {
        let pid = format!("rufus:{}", tool.id);
        self.tev(&pid).store(false, Ordering::SeqCst);
        let e = self.clone();
        self.run(async move {
            let tok = Token::new(vec![e.i.cancel.clone(), e.tev(&pid)]);
            let tx = e.i.tx.clone();
            let res: Result<PathBuf, EngErr> = async {
                let _permit = e.i.sem.acquire().await.map_err(msg)?;
                if tok.is_set() {
                    return Err(EngErr::Cancelled);
                }
                let (src, _d, _v, rel) = e.get_verified(&tool, rel, &tok, &pid, allow_tofu, gpg_required).await?;
                let dir = app_dir().join("rufus_iso");
                std::fs::create_dir_all(&dir)?;
                let dest = dir.join(&rel.iso_name);
                let _ = std::fs::remove_file(&dest);
                if std::fs::rename(&src, &dest).is_err() {
                    std::fs::copy(&src, &dest)?;
                    let _ = std::fs::remove_file(&src);
                }
                Ok(dest)
            }
            .await;
            match res {
                Ok(p) => tx.send(Event::Fetched(tool.id.clone(), p.to_string_lossy().into_owned())),
                Err(EngErr::Cancelled) => {
                    tx.log(crate::tr!("download_interrupted_can_be_resumed", tool.name));
                    tx.send(Event::Fetched(tool.id.clone(), String::new()));
                }
                Err(EngErr::Msg(m)) => {
                    tx.log(format!("[{}] ✖ {}", tool.name, m));
                    tx.send(Event::Fetched(tool.id.clone(), String::new()));
                }
            }
        });
    }

    pub fn verify_usb(&self, items: Vec<(Tool, Option<String>)>, root: String, iso_dir: String) {
        for (t, _) in &items {
            self.tev(&t.id).store(false, Ordering::SeqCst);
        }
        let e = self.clone();
        self.run(async move {
            let usb = e.usb(&root, &iso_dir);
            usb.reload();
            usb.refresh();
            for (tool, expected) in items {
                let tok = Token::new(vec![e.i.cancel.clone(), e.tev(&tool.id)]);
                let Some(rec) = usb.local_info(&tool) else { continue };
                let Some(p) = usb.path_of(&rec) else { continue };
                let cb = emitter(&e.i.tx, &tool.id, "Contrôle");
                let t2 = tok.clone();
                let h = tokio::task::spawn_blocking(move || sha256_file(&p, &|d, t| cb(d, t, 0.0), &t2)).await;
                let h = match h {
                    Ok(Ok(h)) => h,
                    Ok(Err(DlError::Cancelled)) => {
                        e.i.tx.send(Event::Verified(tool.id.clone(), "cancel".into(), String::new()));
                        continue;
                    }
                    _ => {
                        e.i.tx.log(crate::tr!("cannot_read_file", tool.name));
                        continue;
                    }
                };
                let reference = rec.sha256.clone().or(expected);
                if let Some(r) = reference {
                    e.i.tx.send(Event::Verified(tool.id.clone(), if h == r { "ok" } else { "bad" }.into(), h));
                } else {
                    let size = usb.path_of(&rec).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
                    let mut nr = rec.clone();
                    nr.sha256 = Some(h.clone());
                    nr.verified = false;
                    nr.size = size;
                    usb.set_record(&tool.id, nr);
                    usb.save();
                    e.i.tx.send(Event::Verified(tool.id.clone(), "noref".into(), h));
                }
            }
        });
    }

    pub fn ventoy_check(&self, drive: Option<Drive>) {
        let e = self.clone();
        self.spawn(async move {
            let cached = {
                let g = e.i.vt_latest.lock().unwrap();
                match g.1 {
                    Some(t) if t.elapsed() < Duration::from_secs(3600) && !g.0.is_empty() => Some(g.0.clone()),
                    _ => None,
                }
            };
            let latest = match cached {
                Some(l) => l,
                None => match latest_version(&e.i.http).await {
                    Ok(l) => {
                        *e.i.vt_latest.lock().unwrap() = (l.clone(), Some(Instant::now()));
                        l
                    }
                    Err(er) => {
                        e.i.tx.log(crate::tr!("ventoy_latest_version_unavailable", er));
                        e.i.vt_latest.lock().unwrap().0.clone()
                    }
                },
            };
            let mut inst = String::new();
            let mut mount = String::new();
            if let Some(d) = drive {
                mount = d.mountpoint.clone();
                if d.has_ventoy() {
                    inst = tokio::task::spawn_blocking(move || installed_version(&d)).await.ok().flatten().unwrap_or_default();
                }
            }
            e.i.tx.send(Event::VentoyVersions(mount, inst, latest));
        });
    }

    pub fn ventoy(&self, drive: Drive, update: bool, opts: VentoyOpts) {
        let e = self.clone();
        self.run(async move {
            let tx = e.i.tx.clone();
            let res: Result<(i32, String), anyhow::Error> = async {
                let tx2 = tx.clone();
                let log = move |m: String| tx2.log(m);
                let tok = Token::new(vec![e.i.cancel.clone()]);
                let folder = ensure_ventoy(&e.i.http, &log, &tok, &(Arc::new(|_, _, _| {}) as Progress)).await?;
                tx.log(crate::tr!("of_ventoy_on", if update { trn("update") } else { trn("installation") }, drive.mountpoint));
                let d2 = drive.clone();
                Ok(tokio::task::spawn_blocking(move || run_ventoy(&folder, &d2, update, &opts)).await?)
            }
            .await;
            match res {
                Ok((rc, out)) => {
                    if !out.is_empty() {
                        tx.log(out);
                    }
                    tx.send(Event::Finished("__ventoy__".into(), rc == 0, if rc == 0 { trn("ventoy_ready").into() } else { crate::tr!("ventoy_failed_code", rc) }));
                }
                Err(er) => tx.send(Event::Finished("__ventoy__".into(), false, er.to_string())),
            }
        });
    }

    pub fn self_update(&self, info: crate::selfupdate::Info) {
        let e = self.clone();
        self.run(async move {
            e.i.tx.log(crate::tr!("downloading_rescueforge", info.tag));
            let r = crate::selfupdate::download_and_replace(&e.i.http, &info).await.map_err(|er| er.to_string());
            e.i.tx.send(Event::SelfUpdated(r));
        });
    }

    pub fn app_update_check(&self) {
        let e = self.clone();
        self.spawn(async move {
            if let Some(info) = crate::selfupdate::newer_release(&e.i.http).await {
                e.i.tx.send(Event::AppUpdate(info));
            }
        });
    }

    pub fn rufus_check(&self) {
        let e = self.clone();
        self.spawn(async move {
            let latest = match rufus::latest(&e.i.http).await {
                Ok((v, _)) => v,
                Err(er) => {
                    e.i.tx.log(crate::tr!("rufus_latest_version_unavailable", er));
                    String::new()
                }
            };
            e.i.tx.send(Event::RufusVersions(rufus::installed().map(|(v, _)| v).unwrap_or_default(), latest));
        });
    }

    pub fn rufus_install(&self) {
        let e = self.clone();
        self.run(async move {
            let tx = e.i.tx.clone();
            let tx2 = tx.clone();
            let tok = Token::new(vec![e.i.cancel.clone()]);
            let r = rufus::install(&e.i.http, &move |m| tx2.log(m), &tok, &(Arc::new(|_, _, _| {}) as Progress)).await;
            match r {
                Ok(p) => tx.send(Event::Finished("__rufus__".into(), true, crate::tr!("rufus_ready", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))),
                Err(er) => tx.send(Event::Finished("__rufus__".into(), false, er.to_string())),
            }
        });
    }

    fn task_cb(&self, title: &str) -> impl Fn(&str, u64, u64) {
        let (tx, title) = (self.i.tx.clone(), title.to_string());
        let last = Mutex::new(Instant::now() - Duration::from_secs(1));
        move |text: &str, done: u64, total: u64| {
            let mut l = last.lock().unwrap();
            if done >= total || l.elapsed() >= Duration::from_millis(150) {
                *l = Instant::now();
                tx.send(Event::Task { title: title.clone(), text: text.to_string(), done, total });
            }
        }
    }

    pub fn health(&self, root: String, bytes: u64) {
        let e = self.clone();
        let tev = self.tev("__task__");
        tev.store(false, Ordering::SeqCst);
        self.run(async move {
            let title = trn("drive_check").to_string();
            let cb = e.task_cb(&title);
            let tok = Token::new(vec![e.i.cancel.clone(), tev]);
            let r = tokio::task::spawn_blocking(move || {
                crate::health::run(Path::new(&root), bytes, &|ph, d, t| cb(if ph == "write" { trn("writing_test_data") } else { trn("reading_back_and_comparing") }, d, t), &tok)
            })
            .await
            .unwrap_or_else(|_| Err(trn("internal_error").into()));
            let (text, error) = match r {
                Ok(h) if h.bad == 0 => (crate::tr!("no_errors_across_tested_write", crate::util::fmt_u(h.tested), format!("{:.0}", h.write_mbps), format!("{:.0}", h.read_mbps)), false),
                Ok(h) => (
                    crate::tr!(
                        "{} bloc(s) de 1 Mo illisibles ou altérés sur {} testés (premier à {} Mo).\nLa clé est défectueuse ou sa capacité réelle est inférieure à celle annoncée : ne lui confiez pas de données importantes.",
                        h.bad,
                        crate::util::fmt_u(h.tested),
                        h.first_bad.unwrap_or(0) / (1 << 20)
                    ),
                    true,
                ),
                Err(m) => (m, true),
            };
            e.i.tx.send(Event::TaskDone { title, text, error, refresh: false });
        });
    }

    pub fn persistence(&self, root: PathBuf, tool_id: String, image_rel: String, size_mb: u64, flavour: crate::persistence::Flavour) {
        let e = self.clone();
        let tev = self.tev("__task__");
        tev.store(false, Ordering::SeqCst);
        self.run(async move {
            let title = trn("persistence").to_string();
            let cb = e.task_cb(&title);
            let tok = Token::new(vec![e.i.cancel.clone(), tev]);
            let backend = crate::persistence::backend_rel(&tool_id);
            let dest = root.join(&backend);
            let r = tokio::task::spawn_blocking(move || {
                crate::persistence::create(&dest, size_mb, flavour, &|d, t| cb(trn("creating_the_persistence_file"), d, t), &|| tok.is_set()).map_err(|e| e.to_string())?;
                crate::persistence::register(&root, &image_rel, &backend).map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|_| Err(trn("internal_error").into()));
            let (text, error) = match r {
                Ok(_) => (crate::tr!("persistence_created_in_ventoy_json", flavour.label()), false),
                Err(m) => (m, true),
            };
            e.i.tx.send(Event::TaskDone { title, text, error, refresh: false });
        });
    }

    pub fn sync_drives(&self, src: String, dst: String, iso_dir: String, entries: Vec<Entry>, delete_extra: bool) {
        let e = self.clone();
        let tev = self.tev("__task__");
        tev.store(false, Ordering::SeqCst);
        self.run(async move {
            let title = trn("drive_synchronisation").to_string();
            let cb = e.task_cb(&title);
            let tok = Token::new(vec![e.i.cancel.clone(), tev]);
            let r = tokio::task::spawn_blocking(move || crate::compare::sync(&src, &dst, &iso_dir, &entries, delete_extra, &cb, &tok)).await.unwrap_or_else(|_| Err(trn("internal_error").into()));
            let (text, error) = match r {
                Ok((c, d)) => (crate::tr!("file_s_copied_deleted", c, d), false),
                Err(m) => (m, true),
            };
            e.i.tx.send(Event::TaskDone { title, text, error, refresh: true });
        });
    }

    pub fn copy_files(&self, files: Vec<PathBuf>, dest: PathBuf) {
        let e = self.clone();
        let tev = self.tev("__task__");
        tev.store(false, Ordering::SeqCst);
        self.run(async move {
            let title = trn("copy_to_drive").to_string();
            let cb = e.task_cb(&title);
            let tok = Token::new(vec![e.i.cancel.clone(), tev]);
            let r = tokio::task::spawn_blocking(move || {
                let total: u64 = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum::<u64>().max(1);
                let mut base = 0u64;
                for f in &files {
                    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    crate::compare::copy_atomic(f, &dest.join(&name), base, total, &|d, t| cb(&name, d, t), &tok)?;
                    base += std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
                }
                Ok(files.len())
            })
            .await
            .unwrap_or_else(|_| Err(trn("internal_error").into()));
            let (text, error) = match r {
                Ok(n) => (crate::tr!("file_s_copied_to_the", n), false),
                Err(m) => (m, true),
            };
            e.i.tx.send(Event::TaskDone { title, text, error, refresh: true });
        });
    }

    pub fn fetch_icons(&self, jobs: Vec<(String, String)>) {
        let e = self.clone();
        self.spawn(async move {
            let mut homes: Vec<String> = Vec::new();
            for (_, h) in &jobs {
                if !homes.contains(h) {
                    homes.push(h.clone());
                }
            }
            for chunk in homes.chunks(6) {
                let got = futures_util::future::join_all(chunk.iter().map(|h| crate::icons::fetch(&e.i.http, h))).await;
                let mut done = Vec::new();
                for (h, data) in chunk.iter().zip(got) {
                    for (id, jh) in &jobs {
                        if jh != h {
                            continue;
                        }
                        match &data {
                            Some(d) if std::fs::write(crate::icons::path(id), d).is_ok() => done.push(id.clone()),
                            _ => crate::icons::mark_missing(id),
                        }
                    }
                }
                if !done.is_empty() {
                    e.i.tx.send(Event::Icons(done));
                }
            }
        });
    }

    pub fn fetch_community(&self, url: String) {
        let e = self.clone();
        self.run(async move {
            let r = crate::catalog::fetch_remote(&e.i.http, &url).await.map_err(|er| er.to_string());
            e.i.tx.send(Event::Community(r));
        });
    }

    pub fn wipe(&self, drive: Drive, fs: String, label: String, style: String) {
        let e = self.clone();
        self.run(async move {
            let tx = e.i.tx.clone();
            tx.log(crate::tr!("resetting", drive.mountpoint, fs, style.to_uppercase()));
            let (ok, out) = tokio::task::spawn_blocking(move || wipe::format_drive(&drive, &fs, &label, &style)).await.unwrap_or((false, trn("internal_error").into()));
            if !out.is_empty() {
                let tail: String = out.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
                tx.log(tail);
            }
            tx.send(Event::Finished("__wipe__".into(), ok, if ok { trn("drive_reset").into() } else { trn("reset_failed").into() }));
        });
    }
}

fn extract_iso(zpath: &Path, dest: &Path) -> Result<(), EngErr> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(zpath)?).map_err(msg)?;
    let idx = (0..z.len()).find(|&i| z.by_index(i).map(|f| f.name().to_lowercase().ends_with(".iso")).unwrap_or(false)).ok_or_else(|| msg(trn("no_iso_in_the_archive")))?;
    let mut f = z.by_index(idx).map_err(msg)?;
    let mut out = std::fs::File::create(dest)?;
    std::io::copy(&mut f, &mut out)?;
    Ok(())
}
