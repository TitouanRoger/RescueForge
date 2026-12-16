use crate::catalog::{load_catalog, vkey, Release, Tool};
use crate::i18n::trn;
use crate::dialogs::{Act, AddIsoState, CatalogState, CommunityState, CompareState, HealthState, IsoState, Modal, ReportState, SummaryState, VentoyOptsState, WipeState};
use crate::engine::{Engine, Event};
use crate::linkcheck::CheckResult;
use crate::rufus_tab::RufusState;
use crate::settings::{self, Settings};
use crate::sync::{fs_free, status, UsbState};
use crate::theme::{self, Icon, ACCENT, MUTED};
use crate::usb::{is_admin, list_drives, Drive};
use crate::util::{fmt_opt, fmt_u};
use crate::{catalog, ventoyjson, wipe};
use eframe::egui::{self, vec2, Color32, RichText, Sense};
use egui_extras::{Column, TableBuilder};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LOGO: &[u8] = include_bytes!("../assets/logo.png");

#[derive(Clone, Copy, PartialEq)]
pub enum RunSt {
    Run,
    Paused,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Ventoy,
    Rufus,
}

#[derive(Default, Clone)]
pub struct Bar {
    pub frac: f32,
    pub text: String,
}

#[derive(Clone, Default)]
pub struct RowCache {
    pub loc: Option<crate::sync::Rec>,
    pub st: String,
}

pub struct App {
    pub ctx: egui::Context,
    pub engine: Engine,
    rx: Receiver<Event>,
    pub cfg: Settings,
    pub iso_dir: String,
    pub tools: Vec<Tool>,
    pub rel: HashMap<String, Release>,
    pub err: HashMap<String, String>,
    speeds: HashMap<String, f64>,
    pub drives: Vec<Drive>,
    sel_drive: usize,
    pub run: HashMap<String, RunSt>,
    pub usb: Option<Arc<UsbState>>,
    vres: HashMap<String, usize>,
    vlist: Vec<(String, String)>,
    vt_inst: String,
    vt_latest: String,
    vt_key: Option<(String, bool)>,
    analysing: bool,
    verifying: bool,
    installed: bool,
    auto_lc: bool,
    pending_check: HashSet<String>,
    checked: HashMap<String, bool>,
    bars: HashMap<String, Bar>,
    speed_txt: HashMap<String, String>,
    rows: HashMap<String, RowCache>,
    n_upd: usize,
    logs: VecDeque<String>,
    pub busy: bool,
    tab: Tab,
    pub modal: Option<Modal>,
    last_poll: Instant,
    started: Instant,
    auto_lc_done: bool,
    filter: String,
    cat_filter: String,
    broken: HashMap<String, String>,
    icons: HashMap<String, egui::TextureHandle>,
    launch_check: bool,
    launch_done: bool,
    dl_count: usize,
    logo: egui::TextureHandle,
    pub rufus: RufusState,
}

fn load_broken() -> HashMap<String, String> {
    let rows: Vec<CheckResult> = std::fs::read_to_string(catalog::app_dir().join("linkcheck.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    rows.into_iter().filter(|r| !r.ok).map(|r| (r.id, r.detail)).collect()
}

pub fn logo_image() -> egui::ColorImage {
    let img = image::load_from_memory(LOGO).expect("logo").to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

impl App {
    fn load_icon(&mut self, id: &str) {
        let Ok(bytes) = std::fs::read(crate::icons::path(id)) else { return };
        let Ok(img) = image::load_from_memory(&bytes) else { return };
        let img = img.to_rgba8();
        let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
        let tex = self.ctx.load_texture(format!("icon-{id}"), ci, egui::TextureOptions::LINEAR);
        self.icons.insert(id.to_string(), tex);
    }

    fn refresh_icons(&mut self) {
        let ids: Vec<String> = self.tools.iter().map(|t| t.id.clone()).filter(|id| !self.icons.contains_key(id)).collect();
        for id in &ids {
            self.load_icon(id);
        }
        let jobs: Vec<(String, String)> = self.tools.iter().filter(|t| !self.icons.contains_key(&t.id) && crate::icons::wanted(t)).filter_map(|t| crate::icons::target(t).map(|h| (t.id.clone(), h))).collect();
        if !jobs.is_empty() {
            self.engine.fetch_icons(jobs);
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        let cfg = settings::load();
        theme::setup(&cc.egui_ctx, cfg.light);
        crate::i18n::set(&cfg.lang);
        let (engine, rx) = Engine::new(cfg.parallel, cc.egui_ctx.clone());
        let (iso_dir, tools) = load_catalog(None).unwrap_or_else(|_| ("ISO".into(), catalog::load_catalog(None).map(|c| c.1).unwrap_or_default()));
        let logo = cc.egui_ctx.load_texture("logo", logo_image(), egui::TextureOptions::LINEAR);
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            engine,
            rx,
            cfg,
            iso_dir,
            tools,
            rel: HashMap::new(),
            err: HashMap::new(),
            speeds: HashMap::new(),
            drives: Vec::new(),
            sel_drive: 0,
            run: HashMap::new(),
            usb: None,
            vres: HashMap::new(),
            vlist: Vec::new(),
            vt_inst: String::new(),
            vt_latest: String::new(),
            vt_key: None,
            analysing: false,
            verifying: false,
            installed: false,
            auto_lc: false,
            pending_check: HashSet::new(),
            checked: HashMap::new(),
            bars: HashMap::new(),
            speed_txt: HashMap::new(),
            rows: HashMap::new(),
            n_upd: 0,
            logs: VecDeque::new(),
            busy: false,
            tab: Tab::Ventoy,
            modal: None,
            last_poll: Instant::now(),
            started: Instant::now(),
            auto_lc_done: false,
            filter: String::new(),
            cat_filter: String::new(),
            broken: load_broken(),
            icons: HashMap::new(),
            launch_check: false,
            launch_done: false,
            dl_count: 0,
            logo,
            rufus: RufusState::new(),
        };
        crate::downloader::set_limit_mbps(app.cfg.limit_mbps);
        app.refresh_icons();
        app.build_table();
        app.refresh_drives(true);
        if !is_admin() {
            app.log(trn("not_running_as_administrator_ventoy"));
        }
        app.engine.rufus_check();
        app.engine.app_update_check();
        app
    }

    pub fn log(&mut self, m: impl AsRef<str>) {
        self.logs.push_back(format!("{}  {}", chrono::Local::now().format("%H:%M:%S"), m.as_ref()));
        while self.logs.len() > 3000 {
            self.logs.pop_front();
        }
    }

    pub fn save_cfg(&self) {
        settings::save(&self.cfg);
    }

    pub fn drive(&self) -> Option<Drive> {
        self.drives.get(self.sel_drive).cloned()
    }

    pub fn tool(&self, id: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.id == id)
    }

    pub fn info(&mut self, title: &str, text: impl Into<String>, error: bool) {
        self.modal = Some(Modal::Info { title: title.into(), text: text.into(), error });
    }

    pub fn usb_now(&mut self, rescan: bool) -> Option<Arc<UsbState>> {
        let Some(d) = self.drive() else {
            self.usb = None;
            return None;
        };
        let stale = self.usb.as_ref().map(|u| u.root != std::path::Path::new(&d.mountpoint) || u.iso.file_name().map(|n| n.to_string_lossy() != self.iso_dir).unwrap_or(true)).unwrap_or(true);
        if stale {
            self.usb = Some(self.engine.usb(&d.mountpoint, &self.iso_dir));
        }
        if let Some(u) = &self.usb {
            if rescan || stale {
                u.reload();
                u.refresh();
            }
        }
        self.usb.clone()
    }

    pub fn build_table(&mut self) {
        self.bars.clear();
        self.speed_txt.clear();
        for t in &self.tools {
            self.bars.entry(t.id.clone()).or_default();
            self.checked.entry(t.id.clone()).or_insert(false);
        }
        self.refresh_rows(false);
    }

    pub fn refresh_rows(&mut self, rescan: bool) {
        let usb = self.usb_now(rescan);
        let mut n_upd = 0;
        let mut rows = HashMap::new();
        for tl in &self.tools {
            let r = self.rel.get(&tl.id);
            let loc = usb.as_ref().and_then(|u| u.local_info(tl));
            let mut st = status(loc.as_ref(), r).to_string();
            if r.is_none() && self.err.contains_key(&tl.id) {
                st = "Erreur".into();
            }
            if self.pending_check.contains(&tl.id) {
                st = "Analyse…".into();
            }
            if loc.is_some() && st == "Mise à jour" && r.map(|r| !r.manual).unwrap_or(false) {
                n_upd += 1;
            }
            rows.insert(tl.id.clone(), RowCache { loc, st });
        }
        self.rows = rows;
        self.n_upd = n_upd;
        self.refresh_rufus_cache();
    }

    pub fn refresh_drives(&mut self, force: bool) {
        let new = list_drives();
        if !force && new.iter().map(|d| d.display()).collect::<Vec<_>>() == self.drives.iter().map(|d| d.display()).collect::<Vec<_>>() {
            return;
        }
        let cur = self.drive().map(|d| d.mountpoint);
        self.drives = new;
        if force && self.drives.is_empty() {
            self.log(trn("no_usb_drive_detected_only"));
        }
        self.sel_drive = cur.and_then(|c| self.drives.iter().position(|d| d.mountpoint == c)).unwrap_or(0);
        self.on_drive();
    }

    pub fn on_drive(&mut self) {
        match self.drive() {
            None => {
                self.vt_inst.clear();
                self.vt_key = None;
            }
            Some(d) => {
                let key = (d.mountpoint.clone(), d.has_ventoy());
                if self.vt_key.as_ref() != Some(&key) {
                    self.vt_key = Some(key);
                    self.vt_inst.clear();
                    self.engine.ventoy_check(Some(d));
                }
            }
        }
        self.refresh_rows(true);
    }

    fn ventoy_state(&self) -> (String, bool, String) {
        let Some(d) = self.drive() else { return (trn("install_ventoy").into(), false, String::new()) };
        let busy = self.busy || self.engine.pending() > 0;
        let (inst, latest) = (&self.vt_inst, &self.vt_latest);
        if !d.has_ventoy() {
            let l = crate::tr!("ventoy_not_installed", if latest.is_empty() { String::new() } else { crate::tr!("latest_version", latest) });
            return (trn("install_ventoy_erases_the_drive").into(), !busy, l);
        }
        if !inst.is_empty() && !latest.is_empty() {
            if vkey(inst) >= vkey(latest) {
                return (trn("ventoy_up_to_date").into(), false, crate::tr!("ventoy_installed_up_to_date", inst));
            }
            return (crate::tr!("update_ventoy", inst, latest), !busy, crate::tr!("ventoy_installed_version_available", inst, latest));
        }
        if !inst.is_empty() {
            return (trn("update_ventoy_2").into(), false, crate::tr!("ventoy_installed_latest_version_unknown", inst));
        }
        let l = crate::tr!(
            "Ventoy détecté — version illisible{}{}",
            if is_admin() { "" } else { trn("run_rescueforge_as_administrator_to") },
            if latest.is_empty() { String::new() } else { crate::tr!("latest", latest) }
        );
        (trn("update_ventoy_2").into(), !busy, l)
    }

    fn poll_events(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Log(m) => self.log(m),
                Event::Checked(id, r) => self.on_checked(&id, r),
                Event::Progress { id, done, total, speed, phase } => {
                    self.rufus_on_progress(&id, done, total, speed, &phase);
                    self.on_progress(&id, done, total, speed, &phase)
                }
                Event::Finished(id, ok, m) => self.on_finished(&id, ok, &m),
                Event::Verified(id, res, h) => self.on_verified(&id, &res, &h),
                Event::Tested(r) => {
                    if let Some(Modal::Catalog(c)) = &mut self.modal {
                        c.on_test(&r);
                    }
                }
                Event::LinkReport(r) => self.on_linkreport(r),
                Event::VentoyVersions(mount, inst, latest) => {
                    if !latest.is_empty() {
                        self.vt_latest = latest;
                    }
                    if self.drive().map(|d| d.mountpoint == mount).unwrap_or(false) {
                        self.vt_inst = inst;
                    }
                }
                Event::RufusVersions(i, l) => {
                    self.rufus.inst = i;
                    self.rufus.latest = l;
                }
                Event::Icons(ids) => {
                    for id in ids {
                        self.load_icon(&id);
                    }
                }
                Event::Fetched(id, path) => self.on_fetched(&id, &path),
                Event::Busy(b) => self.on_busy(b),
                Event::Task { title, text, done, total } => match &mut self.modal {
                    Some(Modal::Task { text: t, done: d, total: tt, .. }) => {
                        *t = text;
                        *d = done;
                        *tt = total;
                    }
                    None => self.modal = Some(Modal::Task { title, text, done, total }),
                    _ => {}
                },
                Event::TaskDone { title, text, error, refresh } => {
                    self.log(crate::tr!("txt", title, text));
                    self.installed = !error && refresh;
                    self.refresh_drives(true);
                    self.modal = Some(Modal::Info { title, text, error });
                }
                Event::Community(r) => {
                    if let Some(Modal::Community(c)) = &mut self.modal {
                        c.set(r, &self.tools);
                    }
                }
                Event::AppUpdate(info) => {
                    self.log(crate::tr!("new_rescueforge_version_available", info.tag));
                    let auto = info.asset.is_some() && cfg!(windows);
                    self.modal = Some(Modal::Confirm {
                        title: trn("rescueforge_update").into(),
                        text: crate::tr!(
                            "La version {} de RescueForge est disponible (vous avez la {}).\n{}",
                            info.tag,
                            env!("CARGO_PKG_VERSION"),
                            if auto { trn("download_and_install_now_the") } else { trn("open_the_download_page") }
                        ),
                        yes: if auto { trn("update_2").into() } else { trn("open_page").into() },
                        no: trn("later").into(),
                        danger: false,
                        act: if auto { Act::SelfUpdate(info) } else { Act::OpenUrl(info.page) },
                        no_act: None,
                    });
                }
                Event::SelfUpdated(r) => match r {
                    Ok(()) => {
                        self.log(trn("update_installed_restarting"));
                        if let Ok(exe) = std::env::current_exe() {
                            if std::process::Command::new(exe).spawn().is_ok() {
                                std::process::exit(0);
                            }
                        }
                        self.info(trn("update_installed"), trn("restart_rescueforge_to_use_the"), false);
                    }
                    Err(e) => {
                        self.log(crate::tr!("could_not_update_rescueforge", e));
                        self.info(trn("update_failed"), e, true);
                    }
                },
            }
        }
    }

    fn on_checked(&mut self, tid: &str, res: Result<Release, String>) {
        let Some(name) = self.tool(tid).map(|t| t.name.clone()) else { return };
        self.pending_check.remove(tid);
        match res {
            Err(e) => {
                self.log(format!("[{}] ✖ {}", name, e));
                self.err.insert(tid.to_string(), e);
            }
            Ok(rel) => {
                if let Some((st, d)) = &rel.gpg {
                    match st.as_str() {
                        "bad" => self.log(crate::tr!("invalid_gpg_signature", name, d)),
                        "unknown" => self.log(crate::tr!("gpg_signature_could_not_be_2", name, d)),
                        _ => {}
                    }
                } else if !rel.has_hash() && !rel.manual {
                    self.log(crate::tr!("no_official_hash", name, rel.version));
                }
                self.rel.insert(tid.to_string(), rel);
            }
        }
        self.refresh_rows(false);
    }

    fn auto_select(&mut self) {
        self.usb_now(true);
        self.refresh_rows(true);
        let mut n = 0;
        for tl in &self.tools {
            let present = self.rows.get(&tl.id).map(|r| r.loc.is_some()).unwrap_or(false);
            self.checked.insert(tl.id.clone(), present);
            if present {
                n += 1;
            }
        }
        let upd = self.items_present_outdated().len();
        self.log(crate::tr!("scan_finished_tool_s_already", n, upd));
    }

    fn on_progress(&mut self, tid: &str, done: u64, total: u64, speed: f64, phase: &str) {
        if !self.bars.contains_key(tid) {
            return;
        }
        self.run.insert(tid.to_string(), RunSt::Run);
        let pct = if total > 0 { ((done as f64 * 100.0 / total as f64) as i64).clamp(0, 100) } else { 0 };
        let b = self.bars.get_mut(tid).unwrap();
        b.frac = pct as f32 / 100.0;
        b.text = if phase == "En attente" { trn(phase).to_string() } else { format!("{} {}%", trn(phase), pct) };
        let dl = phase == "Téléchargement";
        self.speeds.insert(tid.to_string(), if dl { speed } else { 0.0 });
        let eta = if dl && speed > 0.0 && total > 0 { crate::tr!("min", ((total.saturating_sub(done)) as f64 / speed / 60.0).floor().max(1.0) as i64) } else { String::new() };
        self.speed_txt.insert(tid.to_string(), if dl && speed > 0.0 { format!("{}/s{}", crate::util::fmt(speed), eta) } else { String::new() });
    }

    fn on_finished(&mut self, tid: &str, ok: bool, msg: &str) {
        self.speeds.remove(tid);
        if matches!(tid, "__ventoy__" | "__rufus__" | "__wipe__") {
            self.log(msg);
            if tid == "__ventoy__" {
                self.vt_key = None;
            }
            if tid == "__rufus__" {
                self.engine.rufus_check();
            }
            self.refresh_drives(true);
            return;
        }
        let Some(name) = self.tool(tid).map(|t| t.name.clone()) else { return };
        if msg.starts_with("Annulé") {
            self.run.insert(tid.to_string(), RunSt::Paused);
            if let Some(b) = self.bars.get_mut(tid) {
                b.text = trn("paused").into();
            }
            self.log(crate::tr!("paused_click_to_resume", name));
        } else {
            self.run.remove(tid);
            if let Some(b) = self.bars.get_mut(tid) {
                b.text = if ok { trn("done").into() } else { trn("failed").into() };
                if ok {
                    b.frac = 1.0;
                }
            }
            self.log(format!("[{}] {}", name, if ok { trn("done_2").to_string() } else { format!("✖ {}", msg) }));
            if ok {
                self.installed = true;
                self.dl_count += 1;
            }
        }
        self.speed_txt.insert(tid.to_string(), String::new());
        self.refresh_drives(true);
    }

    fn on_busy(&mut self, busy: bool) {
        self.busy = busy;
        if busy {
            return;
        }
        self.on_drive();
        if self.analysing {
            self.analysing = false;
            self.auto_select();
            if std::mem::take(&mut self.launch_check) {
                let items = self.items_present_outdated();
                if items.is_empty() {
                    self.log(trn("at_launch_everything_is_up"));
                } else {
                    self.start(items);
                }
            }
        }
        if self.dl_count > 0 {
            let n = std::mem::take(&mut self.dl_count);
            if self.cfg.notify && !self.ctx.input(|i| i.focused) {
                crate::notify::toast("RescueForge", &crate::tr!("download_s_finished", n));
            }
        }
        if self.verifying {
            self.verifying = false;
            let (ok, bad, noref) = (self.vres.get("ok").copied().unwrap_or(0), self.vres.get("bad").copied().unwrap_or(0), self.vres.get("noref").copied().unwrap_or(0));
            self.log(crate::tr!("check_finished_intact_corrupted_reference", ok, bad, noref));
            let lines: Vec<String> = self
                .vlist
                .drain(..)
                .map(|(n, r)| match r.as_str() {
                    "ok" => crate::tr!("intact", n),
                    "bad" => crate::tr!("corrupted_download_it_again", n),
                    "noref" => crate::tr!("reference_created", n),
                    _ => crate::tr!("interrupted", n),
                })
                .collect();
            if !lines.is_empty() {
                self.info(trn("iso_verification"), lines.join("\n"), bad > 0);
            }
        }
        if self.installed {
            self.installed = false;
            if self.cfg.ventoy_json_auto && self.drive().map(|d| d.has_ventoy()).unwrap_or(false) {
                self.on_json(true);
            }
        }
    }

    pub fn on_check_public(&mut self) {
        self.on_check();
    }

    fn on_check(&mut self) {
        self.log(trn("checking_online_versions"));
        self.engine.rufus_check();
        let d = self.drive();
        self.vt_key = None;
        if d.is_some() {
            self.engine.ventoy_check(d);
        }
        self.analysing = true;
        self.err.clear();
        self.pending_check = self.tools.iter().map(|t| t.id.clone()).collect();
        self.refresh_rows(false);
        self.engine.check(self.tools.clone());
    }

    pub fn items_present_outdated(&mut self) -> Vec<(Tool, Release)> {
        self.usb_now(true);
        self.refresh_rows(true);
        let mut items = Vec::new();
        for tl in &self.tools {
            let (Some(r), Some(rc)) = (self.rel.get(&tl.id), self.rows.get(&tl.id)) else { continue };
            if !r.manual && rc.loc.is_some() && rc.st == "Mise à jour" {
                items.push((tl.clone(), r.clone()));
            }
        }
        items
    }

    fn items_selected(&mut self) -> Vec<(Tool, Release)> {
        self.usb_now(true);
        self.refresh_rows(true);
        let mut items = Vec::new();
        for tl in &self.tools {
            let Some(r) = self.rel.get(&tl.id) else { continue };
            if r.manual || !self.checked.get(&tl.id).copied().unwrap_or(false) {
                continue;
            }
            if self.rows.get(&tl.id).map(|rc| rc.st != "À jour").unwrap_or(true) {
                items.push((tl.clone(), r.clone()));
            }
        }
        items
    }

    fn selection_estimate(&self) -> (usize, u64, u64, bool) {
        let (mut n, mut total, mut freed, mut unknown) = (0, 0, 0, false);
        for tl in &self.tools {
            let Some(r) = self.rel.get(&tl.id) else { continue };
            let rc = self.rows.get(&tl.id);
            if r.manual || !self.checked.get(&tl.id).copied().unwrap_or(false) || rc.map(|rc| rc.st == "À jour").unwrap_or(false) {
                continue;
            }
            n += 1;
            match r.size {
                Some(s) => total += s,
                None => unknown = true,
            }
            freed += rc.and_then(|rc| rc.loc.as_ref()).map(|l| l.size).unwrap_or(0);
        }
        (n, total, freed, unknown)
    }

    fn confirm_downloads(&mut self, items: Vec<(Tool, Release)>) {
        let Some(d) = self.drive() else { return };
        let usb = self.usb_now(true);
        let free = fs_free(std::path::Path::new(&d.mountpoint)).min(d.total);
        let (mut total, mut freed, mut unknown) = (0u64, 0u64, 0usize);
        let (mut rows, mut warn) = (Vec::new(), Vec::new());
        for (tl, r) in &items {
            let loc = usb.as_ref().and_then(|u| u.local_info(tl));
            let old = loc.as_ref().and_then(|l| usb.as_ref().and_then(|u| u.path_of(l))).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
            freed += old;
            match r.size {
                Some(s) => total += s,
                None => unknown += 1,
            }
            let badge = if matches!(&r.gpg, Some((s, _)) if s == "ok") { trn("gpg") } else if r.has_hash() { "✔" } else { "⚠" };
            if !r.has_hash() {
                warn.push(crate::tr!("no_official_hash_hash_will", tl.name));
            }
            if matches!(&r.gpg, Some((s, _)) if s == "unknown") {
                warn.push(crate::tr!("gpg_signature_could_not_be_3", tl.name));
            }
            rows.push((tl.name.clone(), format!("{} → {}", loc.map(|l| l.version).unwrap_or_else(|| "—".into()), r.version), fmt_opt(r.size), badge.to_string()));
        }
        let after = free as i64 - total as i64 + freed as i64;
        let mut sizes: Vec<u64> = items.iter().map(|(_, r)| r.size.unwrap_or(0)).collect();
        sizes.sort_by(|a, b| b.cmp(a));
        let biggest: u64 = sizes.iter().take(self.cfg.parallel.max(1)).sum();
        if fs_free(&catalog::app_dir()) < biggest {
            warn.push(crate::tr!("not_enough_space_on_the", fmt_u(biggest)));
        }
        if after < 0 {
            self.info(
                trn("not_enough_space"),
                crate::tr!("missing_on_the_drive_to", fmt_u((-after) as u64), fmt_u(total), fmt_u(freed), fmt_u(free)),
                true,
            );
            return;
        }
        let header = crate::tr!(
            "{} fichier(s) — {}{} à télécharger, {} libérés (anciennes versions remplacées).\nEspace libre sur la clé après l'opération : {}",
            items.len(),
            fmt_u(total),
            if unknown > 0 { " + ?" } else { "" },
            fmt_u(freed),
            fmt_u(after as u64)
        );
        self.modal = Some(Modal::Summary(SummaryState { header, rows, warn, items }));
    }

    fn start(&mut self, items: Vec<(Tool, Release)>) {
        if self.drive().is_none() {
            return self.info("RescueForge", trn("no_usb_drive_selected"), false);
        }
        if items.is_empty() {
            return self.log(trn("nothing_to_download_run_scan"));
        }
        self.confirm_downloads(items);
    }

    pub fn do_start(&mut self, items: Vec<(Tool, Release)>) {
        let Some(d) = self.drive() else { return };
        self.log(crate::tr!("download_s_scheduled_in_parallel", items.len(), self.cfg.parallel));
        self.engine.update(items, d.mountpoint, self.iso_dir.clone(), self.cfg.tofu, self.cfg.gpg_required);
    }

    fn on_row_btn(&mut self, tid: &str) {
        if self.run.get(tid) == Some(&RunSt::Run) {
            self.engine.pause(tid);
            if let Some(b) = self.bars.get_mut(tid) {
                b.text = trn("pausing").into();
            }
            return;
        }
        let (Some(d), Some(r)) = (self.drive(), self.rel.get(tid).cloned()) else { return };
        if r.manual {
            return;
        }
        if self.engine.is_cancelling() {
            return self.log(trn("stopping_try_again_in_a"));
        }
        let Some(tl) = self.tool(tid).cloned() else { return };
        self.run.insert(tid.to_string(), RunSt::Run);
        self.engine.update(vec![(tl, r)], d.mountpoint, self.iso_dir.clone(), self.cfg.tofu, self.cfg.gpg_required);
    }

    fn on_pause_all(&mut self) {
        if self.run.values().any(|s| *s == RunSt::Run) {
            self.engine.cancel_all();
            return self.log(trn("pausing_all_downloads"));
        }
        let items: Vec<(Tool, Release)> = self.run.iter().filter(|(_, s)| **s == RunSt::Paused).filter_map(|(t, _)| Some((self.tool(t)?.clone(), self.rel.get(t)?.clone()))).collect();
        let Some(d) = self.drive() else { return };
        if items.is_empty() {
            return;
        }
        if self.engine.is_cancelling() && self.engine.pending() > 0 {
            return self.log(trn("stopping_try_again_in_a"));
        }
        for (t, _) in &items {
            self.run.insert(t.id.clone(), RunSt::Run);
        }
        self.log(crate::tr!("resuming_download_s", items.len()));
        self.engine.update(items, d.mountpoint, self.iso_dir.clone(), self.cfg.tofu, self.cfg.gpg_required);
    }

    fn on_row_trash(&mut self, tid: &str) {
        let Some(tl) = self.tool(tid).cloned() else { return };
        let usb = self.usb_now(true);
        let loc = usb.as_ref().and_then(|u| u.local_info(&tl));
        let Some(p) = loc.as_ref().and_then(|l| usb.as_ref().and_then(|u| u.path_of(l))) else {
            return self.log(crate::tr!("no_iso_to_delete_on", tl.name));
        };
        if self.run.get(tid) == Some(&RunSt::Run) {
            return self.log(crate::tr!("a_download_is_in_progress", tl.name));
        }
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        self.modal = Some(Modal::Confirm {
            title: trn("delete_iso").into(),
            text: crate::tr!("permanently_delete_from_the_drive", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), fmt_u(size), fmt_u(size)),
            yes: trn("delete").into(),
            no: trn("cancel").into(),
            danger: true,
            act: Act::DeleteIso(tid.to_string()),
            no_act: None,
        });
    }

    pub fn do_delete_iso(&mut self, tid: &str) {
        let Some(tl) = self.tool(tid).cloned() else { return };
        let usb = self.usb_now(true);
        let loc = usb.as_ref().and_then(|u| u.local_info(&tl));
        let Some(p) = loc.as_ref().and_then(|l| usb.as_ref().and_then(|u| u.path_of(l))) else { return };
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        if let Err(e) = std::fs::remove_file(&p) {
            return self.log(crate::tr!("could_not_delete", e));
        }
        if let Some(u) = &usb {
            u.reload();
            u.remove_record(tid);
            u.save();
        }
        self.log(crate::tr!("iso_deleted_from_the_drive", tl.name, p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), fmt_u(size)));
        self.refresh_drives(true);
        if self.cfg.ventoy_json_auto && self.drive().map(|d| d.has_ventoy()).unwrap_or(false) {
            self.on_json(true);
        }
    }

    fn on_wipe(&mut self) {
        let Some(d) = self.drive() else { return };
        let (disk, err) = wipe::check_safe(&d);
        if let Some(e) = err {
            return self.info(trn("reset_not_possible"), e, true);
        }
        self.modal = Some(Modal::Wipe(WipeState::new(d, disk)));
    }

    fn on_verify(&mut self) {
        let Some(d) = self.drive() else { return self.log(trn("no_drive_selected")) };
        let usb = self.usb_now(true);
        let mut items = Vec::new();
        for tl in &self.tools {
            let Some(loc) = usb.as_ref().and_then(|u| u.local_info(tl)) else { continue };
            let expected = self.rel.get(&tl.id).and_then(|r| if loc.version == r.version { r.sha256.clone() } else { None });
            items.push((tl.clone(), expected));
        }
        if items.is_empty() {
            return self.log(trn("no_catalogue_iso_on_the"));
        }
        self.vres.clear();
        self.vlist.clear();
        self.verifying = true;
        self.log(crate::tr!("integrity_check_of_iso_s", items.len()));
        self.engine.verify_usb(items, d.mountpoint, self.iso_dir.clone());
    }

    fn on_verified(&mut self, tid: &str, res: &str, h: &str) {
        let Some(name) = self.tool(tid).map(|t| t.name.clone()) else { return };
        self.run.remove(tid);
        *self.vres.entry(res.to_string()).or_insert(0) += 1;
        self.vlist.push((name.clone(), res.to_string()));
        let (m, bar) = match res {
            "ok" => (trn("intact_sha256_matches_the_reference").to_string(), trn("intact_2")),
            "bad" => (trn("different_hash_file_corrupted_or").to_string(), trn("corrupted")),
            "noref" => (crate::tr!("reference_hash_saved_future_checks", &h[..16.min(h.len())]), trn("reference_created_2")),
            _ => (trn("check_interrupted").to_string(), trn("interrupted_2")),
        };
        self.log(format!("[{}] {}", name, m));
        if let Some(b) = self.bars.get_mut(tid) {
            b.text = bar.into();
            if res == "ok" || res == "noref" {
                b.frac = 1.0;
            }
        }
    }

    fn on_iso(&mut self) {
        let Some(usb) = self.usb_now(true) else { return self.log(trn("no_drive_selected")) };
        self.modal = Some(Modal::Iso(Box::new(IsoState::new(usb, self.tools.clone()))));
    }

    pub fn on_json(&mut self, _auto: bool) {
        let Some(usb) = self.usb_now(true) else { return self.log(trn("no_drive_selected")) };
        match ventoyjson::generate(&usb, &self.tools) {
            Ok((n, f)) => self.log(crate::tr!("ventoy_json_updated_menu_name", n, f.display())),
            Err(e) => self.log(crate::tr!("ventoy_json", e)),
        }
    }

    fn on_compare(&mut self) {
        if self.drives.len() < 2 {
            return self.info(trn("compare_two_drives"), trn("plug_in_a_second_usb"), false);
        }
        self.modal = Some(Modal::Compare(Box::new(CompareState::new(self.drives.clone(), self.sel_drive, self.iso_dir.clone()))));
    }

    pub fn ask_copy(&mut self, files: Vec<std::path::PathBuf>) {
        let Some(d) = self.drive() else { return self.info(trn("copy_to_drive_2"), trn("no_usb_drive_selected"), true) };
        let files: Vec<std::path::PathBuf> = files.into_iter().filter(|f| f.is_file() && f.extension().map(|e| e.eq_ignore_ascii_case("iso")).unwrap_or(false)).collect();
        if files.is_empty() {
            return self.info(trn("copy_to_drive_2"), trn("only_iso_files_can_be"), true);
        }
        let total: u64 = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
        let free = fs_free(std::path::Path::new(&d.mountpoint)).min(d.total);
        if total > free {
            return self.info(trn("copy_to_drive_2"), crate::tr!("not_enough_space_to_copy", fmt_u(total), fmt_u(free)), true);
        }
        self.modal = Some(Modal::Confirm {
            title: trn("copy_to_drive_2").into(),
            text: crate::tr!("copy_file_s_to", files.len(), fmt_u(total), d.mountpoint, self.iso_dir),
            yes: trn("copy").into(),
            no: trn("cancel").into(),
            danger: false,
            act: Act::CopyFiles(files),
            no_act: None,
        });
    }

    pub fn copy_files(&mut self, files: Vec<std::path::PathBuf>) {
        if let Some(d) = self.drive() {
            self.engine.copy_files(files, std::path::PathBuf::from(&d.mountpoint).join(&self.iso_dir));
        }
    }

    fn qemu_exe(&mut self) -> Option<std::path::PathBuf> {
        let q = crate::qemu::find();
        if q.is_none() {
            self.info(trn("qemu_not_found"), trn("qemu_is_not_installed_or"), true);
        }
        q
    }

    pub fn qemu_iso(&mut self, iso: &std::path::Path) {
        let Some(q) = self.qemu_exe() else { return };
        match crate::qemu::launch_iso(&q, iso) {
            Ok(()) => self.log(crate::tr!("qemu_started_with", iso.display())),
            Err(e) => self.log(crate::tr!("qemu", e)),
        }
    }

    fn qemu_drive(&mut self) {
        let Some(d) = self.drive() else { return };
        let Some(n) = crate::usb::device_number(&d.mountpoint) else {
            return self.info("QEMU", trn("could_not_identify_the_physical"), true);
        };
        let Some(q) = self.qemu_exe() else { return };
        match crate::qemu::launch_disk(&q, n) {
            Ok(()) => self.log(crate::tr!("qemu_started_on_drive", d.mountpoint)),
            Err(e) => self.log(crate::tr!("qemu", e)),
        }
    }

    fn ventoy_json_backup(&mut self) {
        let Some(usb) = self.usb_now(false) else { return self.log(trn("no_drive_selected")) };
        let src = usb.root.join("ventoy").join("ventoy.json");
        if !src.is_file() {
            return self.log(trn("no_ventoy_json_on_the"));
        }
        if let Some(f) = rfd::FileDialog::new().set_file_name("ventoy.json").add_filter("JSON", &["json"]).save_file() {
            match std::fs::copy(&src, &f) {
                Ok(_) => self.log(crate::tr!("ventoy_json_saved", f.display())),
                Err(e) => self.log(crate::tr!("could_not_save", e)),
            }
        }
    }

    fn ventoy_json_restore(&mut self) {
        let Some(usb) = self.usb_now(false) else { return self.log(trn("no_drive_selected")) };
        let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() else { return };
        let txt = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) => return self.log(crate::tr!("could_not_read", e)),
        };
        if serde_json::from_str::<serde_json::Value>(txt.trim_start_matches('\u{feff}')).is_err() {
            return self.log(trn("this_file_is_not_valid"));
        }
        let dir = usb.root.join("ventoy");
        let dest = dir.join("ventoy.json");
        let _ = std::fs::create_dir_all(&dir);
        if dest.is_file() {
            let _ = std::fs::copy(&dest, dir.join("ventoy.json.bak"));
        }
        match std::fs::write(&dest, txt) {
            Ok(()) => self.log(trn("ventoy_json_restored_the_previous")),
            Err(e) => self.log(crate::tr!("could_not_restore", e)),
        }
    }

    pub fn after_catalog(&mut self, tools: Option<Vec<Tool>>, reset: bool) {
        if reset {
            catalog::reset_user_catalog();
            self.log(trn("original_catalogue_restored"));
        } else if let Some(t) = tools {
            match catalog::save_user_catalog(&t) {
                Ok(()) => self.log(trn("catalogue_saved")),
                Err(e) => return self.log(crate::tr!("catalogue_not_saved", e)),
            }
        }
        if let Ok((iso, tools)) = load_catalog(None) {
            self.iso_dir = iso;
            self.tools = tools;
        }
        self.rel.clear();
        self.err.clear();
        self.refresh_icons();
        self.build_table();
        self.log(trn("click_scan_to_refresh_the"));
    }

    fn on_linkcheck(&mut self) {
        self.log(trn("checking_catalogue_links_resolution_link"));
        self.auto_lc = false;
        self.engine.linkcheck(self.tools.clone());
    }

    fn maybe_auto_linkcheck(&mut self) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        if now - self.cfg.last_linkcheck > 7.0 * 86400.0 {
            self.log(trn("weekly_catalogue_check_in_progress"));
            self.auto_lc = true;
            self.engine.linkcheck(self.tools.clone());
        }
    }

    fn on_linkreport(&mut self, res: Vec<CheckResult>) {
        self.cfg.last_linkcheck = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        self.save_cfg();
        if let Ok(j) = serde_json::to_string_pretty(&res) {
            let _ = std::fs::write(catalog::app_dir().join("linkcheck.json"), j);
        }
        self.broken = res.iter().filter(|r| !r.ok).map(|r| (r.id.clone(), r.detail.clone())).collect();
        let fails: Vec<&CheckResult> = res.iter().filter(|r| !r.ok).collect();
        let auto = std::mem::replace(&mut self.auto_lc, false);
        if auto && !fails.is_empty() && self.cfg.notify && !self.ctx.input(|i| i.focused) {
            crate::notify::toast("RescueForge", &crate::tr!("catalogue_entr_ies_no_longer", fails.len()));
        }
        if auto && fails.is_empty() {
            return self.log(trn("catalogue_check_all_links_are"));
        }
        let m = crate::tr!(
            "Contrôle du catalogue : {}/{} valides{}",
            res.len() - fails.len(),
            res.len(),
            if fails.is_empty() { " ✔".to_string() } else { crate::tr!("to_fix", fails.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")) }
        );
        self.log(m);
        self.modal = Some(Modal::Report(ReportState { title: trn("catalogue_check").into(), rows: res }));
    }

    fn on_ventoy(&mut self) {
        let Some(d) = self.drive() else { return };
        if d.has_ventoy() {
            self.modal = Some(Modal::Confirm {
                title: "Ventoy".into(),
                text: crate::tr!("update_ventoy_on_your_isos", d.mountpoint),
                yes: trn("yes").into(),
                no: trn("no").into(),
                danger: false,
                act: Act::VentoyUpdate,
                no_act: None,
            });
        } else {
            self.modal = Some(Modal::VentoyOpts(VentoyOptsState::new(d)));
        }
    }

    fn draw_ventoy_tab(&mut self, ui: &mut egui::Ui) {
        let (vlabel, venabled, vinfo) = self.ventoy_state();
        ui.horizontal(|ui| {
            if theme::button(ui, &vlabel, venabled).clicked() {
                self.on_ventoy();
            }
            theme::muted(ui, vinfo);
        });

        struct RowView {
            id: String,
            name: String,
            tip: String,
            category: String,
            broken: Option<String>,
            icon: Option<egui::TextureHandle>,
            loc_ver: String,
            loc_tip: String,
            online: String,
            online_tip: String,
            gpg_ok: bool,
            st: String,
            st_tip: String,
            frac: f32,
            bar_txt: String,
            speed: String,
            checked: bool,
            play_on: bool,
            running: bool,
            trash_on: bool,
            url: Option<String>,
        }
        let cats: Vec<String> = {
            let mut c: Vec<String> = self.tools.iter().map(|t| t.category.clone()).collect();
            c.sort();
            c.dedup();
            c
        };
        let needle = self.filter.trim().to_lowercase();
        let cat_filter = self.cat_filter.clone();
        let views: Vec<RowView> = self
            .tools
            .iter()
            .filter(|t| (needle.is_empty() || t.name.to_lowercase().contains(&needle) || t.category.to_lowercase().contains(&needle)) && (cat_filter.is_empty() || t.category == cat_filter))
            .map(|tl| {
                let rc = self.rows.get(&tl.id).cloned().unwrap_or_default();
                let r = self.rel.get(&tl.id);
                let bar = self.bars.get(&tl.id).cloned().unwrap_or_default();
                let running = self.run.get(&tl.id) == Some(&RunSt::Run);
                let (mut online, mut online_tip, mut gpg_ok) = (String::new(), String::new(), false);
                if let Some(r) = r {
                    let gok = matches!(&r.gpg, Some((s, _)) if s == "ok");
                    online = r.version.clone();
                    gpg_ok = gok;
                    online_tip = match &r.gpg {
                        Some((_, d)) if gok => crate::tr!("gpg_signature_verified_key", &d[d.len().saturating_sub(16)..]),
                        Some((_, d)) => crate::tr!("gpg_2", d),
                        None => String::new(),
                    };
                    if let Some(s) = r.size {
                        online_tip.push_str(&crate::tr!("size", fmt_u(s)));
                    }
                }
                let url = tl.open_url();
                RowView {
                    id: tl.id.clone(),
                    name: tl.name.clone(),
                    tip: [tl.description(), tl.notes.as_str(), if url.is_some() { trn("double_click_open_the_official") } else { "" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n"),
                    category: tl.category.clone(),
                    broken: self.broken.get(&tl.id).cloned(),
                    icon: self.icons.get(&tl.id).cloned(),
                    loc_ver: rc.loc.as_ref().map(|l| l.version.clone()).unwrap_or_else(|| "—".into()),
                    loc_tip: rc.loc.as_ref().map(|l| l.file.clone()).unwrap_or_default(),
                    online,
                    online_tip,
                    gpg_ok,
                    st: if rc.st == "?" { String::new() } else { rc.st.clone() },
                    st_tip: if rc.st == "Erreur" { self.err.get(&tl.id).cloned().unwrap_or_default() } else { String::new() },
                    frac: bar.frac,
                    bar_txt: bar.text,
                    speed: self.speed_txt.get(&tl.id).cloned().unwrap_or_default(),
                    checked: self.checked.get(&tl.id).copied().unwrap_or(false),
                    play_on: (self.usb.is_some() && r.map(|r| !r.manual).unwrap_or(false)) || self.run.contains_key(&tl.id),
                    running,
                    trash_on: rc.loc.is_some() && !running,
                    url,
                }
            })
            .collect();

        ui.horizontal(|ui| {
            ui.label(trn("search"));
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(220.0).hint_text(trn("name_or_category")));
            egui::ComboBox::from_id_salt("catfilter").selected_text(if self.cat_filter.is_empty() { trn("all_categories") } else { trn(self.cat_filter.as_str()) }).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.cat_filter, String::new(), trn("all_categories"));
                for c in &cats {
                    ui.selectable_value(&mut self.cat_filter, c.clone(), trn(c));
                }
            });
            theme::muted(ui, crate::tr!("tools", views.len(), self.tools.len()));
        });

        enum RowAct {
            Play(String),
            Trash(String),
            Open(String),
            Check(String, bool),
        }
        let mut acts: Vec<RowAct> = Vec::new();
        let h = (ui.available_height() - 135.0).max(140.0);
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .sense(Sense::click())
            .auto_shrink([false, false])
            .max_scroll_height(h)
            .min_scrolled_height(h)
            .column(Column::exact(30.0))
            .column(Column::initial(250.0).at_least(140.0).clip(true))
            .column(Column::initial(160.0).at_least(80.0).clip(true))
            .column(Column::initial(90.0).at_least(60.0).clip(true))
            .column(Column::initial(110.0).at_least(60.0).clip(true))
            .column(Column::initial(100.0).at_least(60.0).clip(true))
            .column(Column::exact(190.0))
            .column(Column::remainder().at_least(110.0).clip(true))
            .column(Column::exact(40.0))
            .column(Column::exact(40.0))
            .header(26.0, |mut hd| {
                for t in ["", trn("tool"), trn("category"), trn("on_drive"), trn("online"), trn("status"), trn("progress"), trn("speed"), "", ""] {
                    hd.col(|ui| {
                        ui.label(RichText::new(t).color(MUTED()).strong());
                    });
                }
            })
            .body(|body| {
                body.rows(30.0, views.len(), |mut row| {
                    let v = &views[row.index()];
                    row.col(|ui| {
                        let mut c = v.checked;
                        if ui.checkbox(&mut c, "").changed() {
                            acts.push(RowAct::Check(v.id.clone(), c));
                        }
                    });
                    row.col(|ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            theme::avatar(ui, &v.name, &v.category, v.icon.as_ref());
                            ui.label(&v.name).on_hover_text(&v.tip);
                        });
                    });
                    row.col(|ui| {
                        ui.label(trn(&v.category));
                    });
                    row.col(|ui| {
                        ui.label(&v.loc_ver).on_hover_text(&v.loc_tip);
                    });
                    row.col(|ui| {
                        let r = ui
                            .horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.label(&v.online);
                                if let (true, Some(d)) = (v.online.is_empty(), &v.broken) {
                                    ui.label(RichText::new(trn("broken_link")).color(theme::BAD()).size(12.0)).on_hover_text(d);
                                }
                                if v.gpg_ok {
                                    ui.label(RichText::new("GPG✔").color(theme::OK()).size(11.0));
                                }
                            })
                            .response;
                        if !v.online_tip.is_empty() {
                            r.on_hover_text(&v.online_tip);
                        }
                    });
                    row.col(|ui| {
                        let r = ui.label(RichText::new(trn(&v.st)).color(theme::status_color(&v.st)));
                        if !v.st_tip.is_empty() {
                            r.on_hover_text(&v.st_tip);
                        }
                    });
                    row.col(|ui| {
                        theme::bar(ui, v.frac, &v.bar_txt, 180.0, 16.0);
                    });
                    row.col(|ui| {
                        ui.label(&v.speed);
                    });
                    row.col(|ui| {
                        let ic = if v.running { Icon::Pause } else { Icon::Play };
                        if theme::icon_button(ui, ic, v.play_on, trn("download_resume_pause")).clicked() {
                            acts.push(RowAct::Play(v.id.clone()));
                        }
                    });
                    row.col(|ui| {
                        if theme::icon_button(ui, Icon::Trash, v.trash_on, trn("delete_this_iso_from_the")).clicked() {
                            acts.push(RowAct::Trash(v.id.clone()));
                        }
                    });
                    if row.response().double_clicked() {
                        if let Some(u) = &v.url {
                            acts.push(RowAct::Open(u.clone()));
                        }
                    }
                });
            });
        for a in acts {
            match a {
                RowAct::Check(id, c) => {
                    self.checked.insert(id, c);
                }
                RowAct::Play(id) => self.on_row_btn(&id),
                RowAct::Trash(id) => self.on_row_trash(&id),
                RowAct::Open(u) => {
                    let _ = open::that(u);
                }
            }
        }

        let busy = self.busy;
        let has_drive = self.drive().is_some();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if theme::button(ui, trn("scan"), !busy).clicked() {
                self.on_check();
            }
            let upd = if self.n_upd > 0 { crate::tr!("update_my_drive", self.n_upd) } else { trn("update_my_drive_2").to_string() };
            if theme::primary_button(ui, &upd, !busy).clicked() {
                let it = self.items_present_outdated();
                self.start(it);
            }
            if theme::button(ui, trn("download_selection"), !busy).clicked() {
                let it = self.items_selected();
                self.start(it);
            }
            let (n, total, freed, unknown) = self.selection_estimate();
            if n > 0 {
                let free = self.drive().map(|d| d.free).unwrap_or(0);
                let after = free as i64 + freed as i64 - total as i64;
                let txt = crate::tr!("selected_free_afterwards", n, fmt_u(total), if unknown { " +" } else { "" }, if after < 0 { format!("-{}", fmt_u((-after) as u64)) } else { fmt_u(after as u64) });
                ui.label(RichText::new(txt).size(12.0).color(if after < 0 { theme::BAD() } else { MUTED() }));
            }
            let (running, paused) = (self.run.values().filter(|s| **s == RunSt::Run).count(), self.run.values().filter(|s| **s == RunSt::Paused).count());
            let (pl, pe) = if running > 0 { (trn("pause_all").to_string(), true) } else if paused > 0 { (crate::tr!("resume_all", paused), true) } else { (trn("pause_all").to_string(), false) };
            if theme::button(ui, &pl, pe).clicked() {
                self.on_pause_all();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let total: f64 = self.speeds.values().sum();
                theme::muted(ui, format!("{}/s", crate::util::fmt(total.max(0.0))));
                ui.label(trn("speed_2"));
            });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.menu_button(trn("usb_drive"), |ui| {
                ui.set_min_width(260.0);
                if ui.add_enabled(!busy, egui::Button::new(trn("verify_iso_integrity"))).clicked() {
                    self.on_verify();
                    ui.close_menu();
                }
                if ui.add_enabled(!busy, egui::Button::new(trn("iso_manager"))).clicked() {
                    self.on_iso();
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("check_drive_health"))).clicked() {
                    if let Some(d) = self.drive() {
                        self.modal = Some(Modal::Health(HealthState::new(d)));
                    }
                    ui.close_menu();
                }
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("compare_sync_with_another_drive"))).clicked() {
                    self.on_compare();
                    ui.close_menu();
                }
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("add_isos_from_this_pc"))).clicked() {
                    if let Some(files) = rfd::FileDialog::new().add_filter("ISO", &["iso"]).pick_files() {
                        self.ask_copy(files);
                    }
                    ui.close_menu();
                }
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("persistence_menu"))).clicked() {
                    if let Some(usb) = self.usb_now(true) {
                        self.modal = Some(Modal::Persist(Box::new(crate::dialogs::PersistState::new(&usb, &self.tools))));
                    }
                    ui.close_menu();
                }
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("boot_screen_menu"))).clicked() {
                    if let Some(usb) = self.usb_now(true) {
                        self.modal = Some(Modal::Boot(Box::new(crate::dialogs::BootState::new(&usb.root))));
                    }
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(!busy, egui::Button::new(trn("generate_ventoy_json"))).clicked() {
                    self.on_json(false);
                    ui.close_menu();
                }
                if ui.add_enabled(has_drive, egui::Button::new(trn("back_up_ventoy_json"))).clicked() {
                    self.ventoy_json_backup();
                    ui.close_menu();
                }
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("restore_ventoy_json"))).clicked() {
                    self.ventoy_json_restore();
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(has_drive && !busy, egui::Button::new(trn("test_the_drive_in_qemu"))).clicked() {
                    self.qemu_drive();
                    ui.close_menu();
                }
            });
            ui.menu_button(trn("catalogue"), |ui| {
                ui.set_min_width(260.0);
                if ui.add_enabled(!busy, egui::Button::new(trn("add_an_iso"))).clicked() {
                    self.modal = Some(Modal::AddIso(AddIsoState::new()));
                    ui.close_menu();
                }
                if ui.add_enabled(!busy, egui::Button::new(trn("edit_catalogue"))).clicked() {
                    self.modal = Some(Modal::Catalog(Box::new(CatalogState::new(&self.tools))));
                    ui.close_menu();
                }
                if ui.add_enabled(!busy, egui::Button::new(trn("community_catalogue"))).clicked() {
                    self.modal = Some(Modal::Community(Box::new(CommunityState::new(self.cfg.community_url.clone()))));
                    ui.close_menu();
                }
                if ui.add_enabled(!busy, egui::Button::new(trn("test_links"))).clicked() {
                    self.on_linkcheck();
                    ui.close_menu();
                }
            });
            ui.menu_button(trn("settings"), |ui| {
                ui.set_min_width(380.0);
                let mut changed = false;
                ui.label(RichText::new(trn("downloads")).strong().color(ACCENT()));
                egui::Grid::new("set_dl").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(trn("simultaneous"));
                    let mut par = self.cfg.parallel;
                    if ui.add(egui::DragValue::new(&mut par).range(1..=6)).changed() {
                        self.cfg.parallel = par;
                        self.engine.set_parallel(par);
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(trn("speed_limit"));
                    let mut lim = self.cfg.limit_mbps;
                    let r = ui.add(egui::DragValue::new(&mut lim).range(0.0..=10000.0).speed(1.0).custom_formatter(|v, _| if v <= 0.0 { trn("unlimited").to_string() } else { format!("{:.0} Mb/s", v) }));
                    if r.changed() {
                        self.cfg.limit_mbps = lim;
                        crate::downloader::set_limit_mbps(lim);
                        changed = true;
                    }
                    ui.end_row();
                });
                ui.separator();
                ui.label(RichText::new(trn("security")).strong().color(ACCENT()));
                changed |= ui.checkbox(&mut self.cfg.tofu, trn("allow_isos_without_an_official")).on_hover_text(trn("the_hash_is_remembered_at")).changed();
                changed |= ui.checkbox(&mut self.cfg.gpg_required, trn("require_the_gpg_signature_when")).changed();
                ui.separator();
                ui.label(RichText::new(trn("automation")).strong().color(ACCENT()));
                changed |= ui.checkbox(&mut self.cfg.ventoy_json_auto, trn("update_ventoy_json_after_each")).changed();
                changed |= ui.checkbox(&mut self.cfg.auto_iso, trn("check_for_iso_updates_at")).changed();
                changed |= ui.checkbox(&mut self.cfg.notify, trn("notify_when_downloads_finish")).changed();
                ui.horizontal(|ui| {
                    ui.label(trn("language"));
                    let mut lang = self.cfg.lang.clone();
                    let langs = crate::i18n::available();
                    let shown = langs.iter().find(|(c, _)| *c == lang).map(|(_, n)| n.clone()).unwrap_or_default();
                    egui::ComboBox::from_id_salt("lang").selected_text(shown).show_ui(ui, |ui| {
                        for (code, name) in &langs {
                            ui.selectable_value(&mut lang, code.to_string(), name.as_str());
                        }
                    });
                    if lang != self.cfg.lang {
                        crate::i18n::set(&lang);
                        self.cfg.lang = lang;
                        changed = true;
                    }
                });
                ui.separator();
                ui.label(RichText::new(trn("display")).strong().color(ACCENT()));
                if ui.checkbox(&mut self.cfg.light, trn("light_theme")).changed() {
                    theme::apply(&self.ctx, self.cfg.light);
                    changed = true;
                }
                let mut portable = crate::catalog::portable_marker();
                if ui.checkbox(&mut portable, trn("portable_mode_data_next_to")).on_hover_text(trn("restart_required_the_settings_and")).changed() {
                    match crate::catalog::set_portable(portable) {
                        Ok(()) => self.log(trn("portable_mode_changed_restart_rescueforge")),
                        Err(e) => self.log(crate::tr!("portable_mode_failed", e)),
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(trn("text_size"));
                    let mut sc = self.cfg.scale;
                    if ui.add(egui::DragValue::new(&mut sc).range(0.8..=1.6).speed(0.05).fixed_decimals(2)).changed() {
                        self.cfg.scale = sc;
                        changed = true;
                    }
                });
                if changed {
                    self.save_cfg();
                }
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        if self.last_poll.elapsed() >= Duration::from_secs(3) {
            self.last_poll = Instant::now();
            if self.modal.is_none() {
                self.refresh_drives(false);
            }
        }
        if !self.auto_lc_done && self.started.elapsed() >= Duration::from_secs(4) {
            self.auto_lc_done = true;
            self.maybe_auto_linkcheck();
        }
        self.poll_rufus_process();
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() && self.modal.is_none() && !self.busy {
            self.ask_copy(dropped);
        }
        if (ctx.zoom_factor() - self.cfg.scale).abs() > 0.001 {
            ctx.set_zoom_factor(self.cfg.scale);
        }
        if !self.launch_done && self.started.elapsed() >= Duration::from_secs(6) {
            self.launch_done = true;
            if self.cfg.auto_iso && self.drive().is_some() && !self.busy {
                self.launch_check = true;
                self.on_check();
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));

        egui::TopBottomPanel::bottom("log").exact_height(130.0).frame(egui::Frame::none().fill(theme::BG()).inner_margin(egui::Margin { left: 18.0, right: 18.0, top: 4.0, bottom: 12.0 })).show(ctx, |ui| {
            egui::Frame::none().fill(theme::PANEL()).stroke(egui::Stroke::new(1.0_f32, theme::BORDER())).rounding(8.0_f32).inner_margin(8.0_f32).show(ui, |ui| {
                egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for l in &self.logs {
                        ui.label(RichText::new(l).monospace().size(12.0).color(theme::LOGCOL()));
                    }
                });
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::BG()).inner_margin(egui::Margin { left: 18.0, right: 18.0, top: 14.0, bottom: 4.0 })).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.image((self.logo.id(), vec2(64.0, 64.0)));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new("RescueForge").size(24.0).strong().color(ACCENT()));
                    theme::muted(ui, trn("multiboot_rescue_usb_drive_always"));
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(trn("usb_drive_2"));
                let cur = self.drive().map(|d| d.display()).unwrap_or_else(|| trn("no_drive_detected").into());
                let mut sel = self.sel_drive;
                egui::ComboBox::from_id_salt("drive").width(430.0).selected_text(cur).show_ui(ui, |ui| {
                    for (i, d) in self.drives.iter().enumerate() {
                        ui.selectable_value(&mut sel, i, d.display());
                    }
                });
                if sel != self.sel_drive {
                    self.sel_drive = sel;
                    self.on_drive();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = theme::button(ui, trn("reset_drive"), !self.busy && self.drive().is_some()).on_hover_text(trn("uninstalls_ventoy_rufus_erases_everything"));
                    if r.clicked() {
                        self.on_wipe();
                    }
                });
            });
            match self.drive() {
                Some(d) => {
                    let used = d.total.saturating_sub(d.free);
                    theme::bar(ui, used as f32 / d.total.max(1) as f32, &crate::tr!("free_of", fmt_u(d.free), fmt_u(d.total)), ui.available_width(), 18.0);
                }
                None => theme::bar(ui, 0.0, trn("no_drive_detected"), ui.available_width(), 18.0),
            }
            ui.horizontal(|ui| {
                for (t, label) in [(Tab::Ventoy, trn("ventoy_multiboot")), (Tab::Rufus, trn("rufus_single_iso"))] {
                    let sel = self.tab == t;
                    let b = egui::Button::new(RichText::new(label).color(if sel { ACCENT() } else { MUTED() }).strong()).fill(if sel { theme::BG() } else { theme::BTN() }).stroke(egui::Stroke::new(1.0_f32, if sel { ACCENT() } else { theme::BORDER() }));
                    if ui.add(b).clicked() {
                        self.tab = t;
                    }
                }
            });
            egui::Frame::none().stroke(egui::Stroke::new(1.0_f32, theme::BORDER())).rounding(8.0_f32).inner_margin(10.0_f32).show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), ui.available_height()));
                match self.tab {
                    Tab::Ventoy => self.draw_ventoy_tab(ui),
                    Tab::Rufus => self.draw_rufus_tab(ui),
                }
            });
        });

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let screen = ctx.screen_rect();
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            p.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
            p.text(screen.center(), egui::Align2::CENTER_CENTER, trn("drop_isos_to_copy_them"), egui::FontId::proportional(24.0), ACCENT());
        }

        self.draw_modal(ctx);
    }
}
