use crate::app::App;
use crate::i18n::trn;
use crate::catalog::{norm_version, Release, Tool};
use crate::dialogs::{Act, Modal};
use crate::rufus;
use crate::settings::RufusRec;
use crate::theme::{self, MUTED};
use crate::usb::volume_serial;
use crate::util::{fmt_opt, fmt_u};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct RufusPending {
    pub tool: String,
    pub name: String,
    pub version: String,
}

pub struct RufusState {
    pub inst: String,
    pub latest: String,
    pub sel: Option<String>,
    pub pending: Option<RufusPending>,
    pub proc: Option<std::process::Child>,
    pub frac: f32,
    pub bar_txt: String,
    found: Option<PathBuf>,
    cur: Option<RufusRec>,
    upd_target: Option<String>,
}

impl RufusState {
    pub fn new() -> RufusState {
        RufusState { inst: String::new(), latest: String::new(), sel: None, pending: None, proc: None, frac: 0.0, bar_txt: String::new(), found: None, cur: None, upd_target: None }
    }
}

fn is_manual(tool: &Tool, rel: Option<&Release>) -> bool {
    matches!(tool.src_type().as_str(), "manual" | "fido") || rel.map(|r| r.manual).unwrap_or(false)
}

fn find_iso(tool: &Tool) -> Option<PathBuf> {
    let rx = tool.local_rx()?;
    let mut best: Option<(PathBuf, std::time::SystemTime)> = None;
    let dirs = [dirs::download_dir(), dirs::desktop_dir(), Some(crate::catalog::app_dir().join("rufus_iso"))];
    for d in dirs.into_iter().flatten() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.to_lowercase().ends_with(".iso") || !rx.is_match(&name) {
                continue;
            }
            let Ok(m) = e.metadata().and_then(|m| m.modified()) else { continue };
            if best.as_ref().map(|(_, t)| m > *t).unwrap_or(true) {
                best = Some((e.path(), m));
            }
        }
    }
    best.map(|b| b.0)
}

impl App {
    fn rufus_items(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        for t in &self.tools {
            let r = self.rel.get(&t.id);
            if is_manual(t, r) {
                v.push((t.id.clone(), crate::tr!("manual_iso", t.name)));
            } else if let Some(r) = r {
                v.push((t.id.clone(), format!("{} — {}", t.name, r.version)));
            }
        }
        v
    }

    fn rufus_selected_id(&self) -> Option<String> {
        let items = self.rufus_items();
        match &self.rufus.sel {
            Some(s) if items.iter().any(|(i, _)| i == s) => Some(s.clone()),
            _ => items.first().map(|(i, _)| i.clone()),
        }
    }

    fn rufus_selected(&self) -> Option<(Tool, Option<Release>)> {
        let id = self.rufus_selected_id()?;
        Some((self.tool(&id)?.clone(), self.rel.get(&id).cloned()))
    }

    pub fn refresh_rufus_cache(&mut self) {
        self.rufus.found = self.rufus_selected().and_then(|(t, r)| if is_manual(&t, r.as_ref()) { find_iso(&t) } else { None });
        self.rufus.cur = self.drive().and_then(|d| self.cfg.rufus_installs.get(&volume_serial(&d.mountpoint)).cloned());
        self.rufus.upd_target = self.rufus.cur.as_ref().and_then(|rec| {
            let r2 = self.rel.get(&rec.tool)?;
            (!r2.manual && norm_version(&r2.version) != norm_version(&rec.version)).then(|| rec.tool.clone())
        });
    }

    pub fn draw_rufus_tab(&mut self, ui: &mut egui::Ui) {
        let win = cfg!(windows);
        ui.label(RichText::new("Rufus").strong());
        ui.label(trn("writes_one_bootable_iso_to"));
        ui.add_space(6.0);

        let (inst, latest) = (self.rufus.inst.clone(), self.rufus.latest.clone());
        let txt = if !win {
            trn("rufus_is_only_available_on").to_string()
        } else if inst.is_empty() {
            crate::tr!("rufus_is_not_installed", if latest.is_empty() { String::new() } else { crate::tr!("latest_version", latest) })
        } else if !latest.is_empty() && norm_version(&inst) != latest && inst != latest {
            crate::tr!("rufus_installed_version_available", inst, latest)
        } else {
            crate::tr!("rufus_installed", inst, if latest.is_empty() { "" } else { trn("up_to_date") })
        };
        let outdated = !inst.is_empty() && !latest.is_empty() && inst != latest;
        let inst_label = if inst.is_empty() { trn("install_rufus").to_string() } else if outdated { crate::tr!("update_rufus", inst, latest) } else { trn("rufus_up_to_date").to_string() };
        ui.horizontal(|ui| {
            ui.label(txt);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, trn("launch_rufus"), win && !inst.is_empty()).clicked() {
                    if let Some((_, exe)) = rufus::installed() {
                        let _ = rufus::launch(&exe, None);
                    }
                }
                if theme::button(ui, &inst_label, win && (inst.is_empty() || outdated) && !self.busy).clicked() {
                    self.engine.rufus_install();
                }
            });
        });
        ui.add_space(6.0);

        ui.label(RichText::new(trn("iso_to_write_with_rufus")).strong());
        let items = self.rufus_items();
        let sel_id = self.rufus_selected_id();
        ui.horizontal(|ui| {
            let cur_label = items.iter().find(|(i, _)| Some(i) == sel_id.as_ref()).map(|(_, l)| l.clone()).unwrap_or_else(|| trn("click_refresh_versions").into());
            let mut new_sel = sel_id.clone();
            egui::ComboBox::from_id_salt("rufus_iso").width(520.0).selected_text(cur_label).show_ui(ui, |ui| {
                for (id, label) in &items {
                    ui.selectable_value(&mut new_sel, Some(id.clone()), label);
                }
            });
            if new_sel != sel_id {
                self.rufus.sel = new_sel;
                self.refresh_rufus_cache();
            }
            if theme::button(ui, trn("refresh_versions"), !self.busy).clicked() {
                self.log(trn("checking_online_versions"));
                self.on_check_public();
            }
        });

        let d = self.drive();
        let sel = self.rufus_selected();
        let manual = sel.as_ref().map(|(t, r)| is_manual(t, r.as_ref())).unwrap_or(false);
        let info = match (&sel, &d) {
            (Some((t, _)), _) if manual => {
                let _ = t;
                match &self.rufus.found {
                    Some(f) => crate::tr!("manual_iso_found", f.display(), fmt_u(std::fs::metadata(f).map(|m| m.len()).unwrap_or(0))),
                    None => trn("manual_iso_download_it_from").to_string(),
                }
            }
            (Some((_, Some(rel))), Some(d)) => {
                let over = rel.size.map(|s| s as f64 > d.total as f64 * 0.98).unwrap_or(false);
                crate::tr!("online_version_size_drive", rel.version, fmt_opt(rel.size), fmt_u(d.total), if over { trn("iso_larger_than_the_drive") } else { "" })
            }
            _ => String::new(),
        };
        theme::muted(ui, info);
        match &self.rufus.cur {
            Some(rec) => {
                let state = match self.rufus.upd_target.as_ref().and_then(|t| self.rel.get(t)) {
                    Some(r2) => crate::tr!("version_available", r2.version),
                    None => if self.rel.get(&rec.tool).map(|r| !r.manual).unwrap_or(false) { trn("up_to_date_2").to_string() } else { String::new() },
                };
                ui.label(crate::tr!("iso_installed_with_rufus_on", rec.name, rec.version, rec.date, state));
            }
            None => {
                ui.label(trn("no_rufus_iso_remembered_for"));
            }
        }

        let busy = self.rufus.pending.is_some();
        let ok = win && !inst.is_empty() && d.is_some() && !busy;
        ui.horizontal_wrapped(|ui| {
            if theme::primary_button(ui, trn("install_change_the_iso_with"), ok && sel.is_some() && (sel.as_ref().map(|s| s.1.is_some()).unwrap_or(false) || manual)).clicked() {
                self.rufus_on_install();
            }
            if theme::button(ui, trn("update_the_installed_iso"), ok && self.rufus.upd_target.is_some()).clicked() {
                if let Some(t) = self.rufus.upd_target.clone() {
                    self.rufus_start(&t);
                }
            }
            if theme::button(ui, trn("pick_a_local_iso"), ok).clicked() {
                self.rufus_pick_local(None);
            }
            let page = sel.as_ref().and_then(|(t, _)| t.src("page_url")).is_some() && manual;
            if theme::button(ui, trn("open_the_download_page_2"), page).clicked() {
                self.rufus_open_page();
            }
        });
        theme::bar(ui, self.rufus.frac, &self.rufus.bar_txt, ui.available_width(), 18.0);
        ui.label(RichText::new(trn("windows_10_11_rufus_can")).color(MUTED()));
    }

    fn rufus_open_page(&mut self) {
        if let Some((t, _)) = self.rufus_selected() {
            if let Some(u) = t.src("page_url") {
                let _ = open::that(u);
            }
        }
    }

    fn rufus_on_install(&mut self) {
        let Some((tool, rel)) = self.rufus_selected() else { return };
        if is_manual(&tool, rel.as_ref()) {
            return self.rufus_manual(&tool);
        }
        if rel.is_some() {
            self.rufus_start(&tool.id);
        }
    }

    fn rufus_manual(&mut self, tool: &Tool) {
        if self.drive().is_none() {
            return self.info("RescueForge", trn("no_usb_drive_selected"), false);
        }
        match find_iso(tool) {
            Some(f) => {
                let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
                self.modal = Some(Modal::Confirm {
                    title: trn("iso_found").into(),
                    text: crate::tr!("use_this_iso", f.display(), fmt_u(size)),
                    yes: trn("yes").into(),
                    no: trn("no").into(),
                    danger: false,
                    act: Act::RufusUseFound { tool_id: tool.id.clone(), path: f },
                    no_act: Some(Act::RufusManualBox { tool_id: tool.id.clone() }),
                });
            }
            None => self.modal = Some(Modal::RufusManual { tool_id: tool.id.clone() }),
        }
    }

    pub fn rufus_manual_page(&mut self, tool_id: &str) {
        if let Some(t) = self.tool(tool_id).cloned() {
            if let Some(u) = t.src("page_url") {
                let _ = open::that(u);
            }
            self.log(crate::tr!("rufus_page_opened_once_is", t.name));
        }
    }

    pub fn rufus_pick_local(&mut self, tool_id: Option<String>) {
        let mut dlg = rfd::FileDialog::new().set_title(trn("pick_an_iso")).add_filter(trn("iso_images"), &["iso"]);
        if let Some(d) = dirs::download_dir() {
            dlg = dlg.set_directory(d);
        }
        if let Some(f) = dlg.pick_file() {
            if self.drive().is_some() {
                self.rufus_use_local(f, tool_id);
            }
        }
    }

    fn rufus_space_ok(&mut self, size: u64) -> bool {
        let Some(d) = self.drive() else { return false };
        if size > 0 && size as f64 > d.total as f64 * 0.98 {
            self.info(trn("drive_too_small"), crate::tr!("the_iso_is_but_the", fmt_u(size), fmt_u(d.total)), true);
            return false;
        }
        true
    }

    fn rufus_erase_confirm(&mut self, name: &str, act: Act) {
        let Some(d) = self.drive() else { return };
        self.modal = Some(Modal::Confirm {
            title: trn("rufus_will_erase_the_drive").into(),
            text: crate::tr!("rufus_will_erase_everything_on", d.mountpoint, fmt_u(d.total), name),
            yes: trn("yes").into(),
            no: trn("no").into(),
            danger: true,
            act,
            no_act: None,
        });
    }

    pub fn rufus_use_local(&mut self, f: PathBuf, tool_id: Option<String>) {
        let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
        if !self.rufus_space_ok(size) {
            return;
        }
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.rufus_erase_confirm(&name, Act::RufusLaunchLocal { path: f, tool_id });
    }

    pub fn rufus_launch_local(&mut self, f: PathBuf, tool_id: Option<String>) {
        let tool = tool_id.as_ref().and_then(|t| self.tool(t)).cloned();
        let fname = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut ver = "local".to_string();
        if let Some(rx) = tool.as_ref().and_then(|t| t.local_rx()) {
            if let Some(v) = rx.search(&fname).and_then(|m| m.name("v").map(String::from)) {
                ver = v;
            }
        }
        self.rufus.pending = Some(RufusPending { tool: tool.as_ref().map(|t| t.id.clone()).unwrap_or_default(), name: tool.as_ref().map(|t| t.name.clone()).unwrap_or(fname), version: ver });
        self.rufus_launch(&f);
    }

    pub fn rufus_start(&mut self, tool_id: &str) {
        let (Some(tool), Some(rel)) = (self.tool(tool_id).cloned(), self.rel.get(tool_id).cloned()) else { return };
        if self.drive().is_none() {
            return self.info("RescueForge", trn("no_usb_drive_selected"), false);
        }
        if rufus::installed().is_none() {
            return self.info("Rufus", trn("install_rufus_first_button_at"), false);
        }
        if !self.rufus_space_ok(rel.size.unwrap_or(0)) {
            return;
        }
        let label = format!("{} {}", tool.name, rel.version);
        self.rufus_erase_confirm(&label, Act::RufusStart { tool_id: tool_id.to_string() });
    }

    pub fn rufus_do_start(&mut self, tool_id: &str) {
        let (Some(tool), Some(rel)) = (self.tool(tool_id).cloned(), self.rel.get(tool_id).cloned()) else { return };
        self.rufus.pending = Some(RufusPending { tool: tool.id.clone(), name: tool.name.clone(), version: rel.version.clone() });
        self.rufus.frac = 0.0;
        self.rufus.bar_txt = trn("waiting").into();
        self.log(crate::tr!("rufus_preparing_verified_download", tool.name, rel.version));
        self.engine.fetch_iso(tool, rel, self.cfg.tofu, self.cfg.gpg_required);
    }

    pub fn rufus_on_progress(&mut self, pid: &str, done: u64, total: u64, speed: f64, phase: &str) {
        if !pid.starts_with("rufus:") {
            return;
        }
        let pct = if total > 0 { ((done as f64 * 100.0 / total as f64) as i64).clamp(0, 100) } else { 0 };
        self.rufus.frac = pct as f32 / 100.0;
        self.rufus.bar_txt = format!("{} {}%{}", trn(phase), pct, if phase == "Téléchargement" && speed > 0.0 { format!(" — {}/s", crate::util::fmt(speed)) } else { String::new() });
    }

    pub fn on_fetched(&mut self, tid: &str, path: &str) {
        if self.rufus.pending.as_ref().map(|p| p.tool != tid).unwrap_or(true) {
            return;
        }
        if path.is_empty() {
            self.rufus.pending = None;
            self.rufus.bar_txt = trn("failed").into();
            return;
        }
        self.rufus.frac = 1.0;
        self.rufus.bar_txt = trn("iso_ready_and_verified").into();
        self.rufus_launch(&PathBuf::from(path));
    }

    fn rufus_launch(&mut self, path: &std::path::Path) {
        let Some((_, exe)) = rufus::installed() else {
            self.rufus.pending = None;
            return self.log(trn("could_not_start_rufus_not"));
        };
        match rufus::launch(&exe, Some(path)) {
            Ok(c) => {
                self.rufus.proc = Some(c);
                self.log(crate::tr!("rufus_started_with_pick_the", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
            }
            Err(e) => {
                self.rufus.pending = None;
                self.log(crate::tr!("could_not_start_rufus", e));
            }
        }
    }

    pub fn poll_rufus_process(&mut self) {
        let Some(c) = self.rufus.proc.as_mut() else { return };
        if matches!(c.try_wait(), Ok(None)) {
            self.ctx.request_repaint_after(Duration::from_secs(2));
            return;
        }
        self.rufus.proc = None;
        if let Some(p) = self.rufus.pending.take() {
            self.modal = Some(Modal::Confirm {
                title: trn("rufus_finished").into(),
                text: crate::tr!("rufus_has_closed_was_the", p.name, p.version),
                yes: trn("yes").into(),
                no: trn("no").into(),
                danger: false,
                act: Act::RufusDone { tool: p.tool, name: p.name, version: p.version },
                no_act: None,
            });
        }
    }

    pub fn rufus_done(&mut self, tool: String, name: String, version: String) {
        self.refresh_drives(true);
        let ser = self.drive().map(|d| volume_serial(&d.mountpoint)).unwrap_or_default();
        if !ser.is_empty() {
            self.cfg.rufus_installs.insert(ser, RufusRec { tool, name: name.clone(), version: version.clone(), date: chrono::Local::now().format("%Y-%m-%d").to_string() });
            self.save_cfg();
            self.log(crate::tr!("rufus_iso_remembered_for_this", name, version));
        }
        self.refresh_rufus_cache();
    }
}
