use crate::app::App;
use crate::i18n::trn;
use crate::catalog::{Release, Tool};
use crate::compare::{self, Diff, Entry};
use crate::linkcheck::CheckResult;
use crate::rx::Rx;
use crate::sync::{fs_free, UsbState};
use crate::theme::{self, ACCENT, BAD, GOLD, MUTED, OK};
use crate::usb::Drive;
use crate::util::fmt_u;
use crate::ventoy::VentoyOpts;
use eframe::egui::{self, vec2, Color32, Order, RichText};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub enum Act {
    DeleteIso(String),
    VentoyUpdate,
    VentoyInstall(Drive, VentoyOpts),
    WipeGo { drive: Drive, fs: String, label: String, style: String },
    StartDownloads(Vec<(Tool, Release)>),
    IsoClosed { changed: bool },
    CatalogSave(Vec<Tool>),
    CatalogReset,
    RufusUseFound { tool_id: String, path: PathBuf },
    RufusManualBox { tool_id: String },
    RufusLaunchLocal { path: PathBuf, tool_id: Option<String> },
    RufusStart { tool_id: String },
    RufusDone { tool: String, name: String, version: String },
    AddTool(Tool),
    OpenUrl(String),
    SelfUpdate(crate::selfupdate::Info),
    QemuIso(PathBuf),
    HealthGo(u64),
    SyncDrives { src: Drive, dst: Drive, entries: Vec<Entry>, del: bool },
    CopyFiles(Vec<PathBuf>),
    PersistAsk { tool_id: String, name: String, image_rel: String, size_mb: u64, exists: bool },
    PersistGo { tool_id: String, image_rel: String, size_mb: u64 },
    BootApply { image: Option<PathBuf>, mode: String, icons: bool, dim: bool },
    BootReset,
    CancelTask,
    CommunityFetch(String),
    AddTools(Vec<Tool>),
}

pub enum Modal {
    Info { title: String, text: String, error: bool },
    Confirm { title: String, text: String, yes: String, no: String, danger: bool, act: Act, no_act: Option<Act> },
    Summary(SummaryState),
    VentoyOpts(VentoyOptsState),
    Wipe(WipeState),
    Iso(Box<IsoState>),
    Report(ReportState),
    Catalog(Box<CatalogState>),
    RufusManual { tool_id: String },
    AddIso(AddIsoState),
    Health(HealthState),
    Task { title: String, text: String, done: u64, total: u64 },
    Compare(Box<CompareState>),
    Community(Box<CommunityState>),
    Persist(Box<PersistState>),
    Boot(Box<BootState>),
}

enum Out {
    Keep,
    Close,
    Act(Act),
    Next(Modal),
}

pub struct SummaryState {
    pub header: String,
    pub rows: Vec<(String, String, String, String)>,
    pub warn: Vec<String>,
    pub items: Vec<(Tool, Release)>,
}

fn draw_summary(ui: &mut egui::Ui, s: &SummaryState) -> Out {
    ui.label(&s.header);
    ui.add_space(6.0);
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        egui::Grid::new("sum").striped(true).num_columns(4).spacing([18.0, 4.0]).show(ui, |ui| {
            for h in [trn("tool"), trn("version"), trn("size_2"), trn("check")] {
                ui.label(RichText::new(h).color(MUTED()).strong());
            }
            ui.end_row();
            for (a, b, c, d) in &s.rows {
                ui.label(a);
                ui.label(b);
                ui.label(c);
                ui.label(d);
                ui.end_row();
            }
        });
    });
    theme::muted(ui, trn("gpg_signature_verified_official_hash"));
    if !s.warn.is_empty() {
        ui.add_space(4.0);
        ui.label(theme::warn_text(format!("⚠ {}", s.warn.join("\n⚠ "))));
    }
    ui.add_space(8.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if theme::primary_button(ui, trn("download"), true).clicked() {
            out = Out::Act(Act::StartDownloads(s.items.clone()));
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

const EFI: u64 = 33_554_432;
const MIN_DATA: u64 = 256_000_000;

pub struct VentoyOptsState {
    drive: Drive,
    gpt: bool,
    fs: usize,
    secure_boot: bool,
    reserve: u64,
    nochk: bool,
    nondest: bool,
    err: Option<String>,
    small_ack: bool,
}

impl VentoyOptsState {
    pub fn new(drive: Drive) -> Self {
        VentoyOptsState { drive, gpt: false, fs: 0, secure_boot: true, reserve: 0, nochk: false, nondest: false, err: None, small_ack: false }
    }
    fn usable(&self) -> i64 {
        self.drive.total as i64 - (self.reserve * 1_000_000) as i64 - if self.nondest { 0 } else { EFI as i64 }
    }
}

fn draw_ventoy_opts(ui: &mut egui::Ui, s: &mut VentoyOptsState) -> Out {
    let d = s.drive.clone();
    if s.nondest {
        ui.label(theme::warn_text(crate::tr!("i_ventoy_will_be_added", d.mountpoint)));
    } else {
        ui.label(theme::warn_text(crate::tr!("installing_ventoy_on_erases_all", d.mountpoint, fmt_u(d.total))));
    }
    theme::muted(ui, crate::tr!("drive_capacity_usable_space_after", fmt_u(d.total), fmt_u(s.usable().max(0) as u64)));
    ui.add_space(6.0);
    let en = !s.nondest;
    egui::Grid::new("vopts").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
        ui.label(trn("partition_style"));
        ui.add_enabled_ui(en, |ui| {
            egui::ComboBox::from_id_salt("vstyle").selected_text(if s.gpt { trn("gpt_recent_uefi_disks_2") } else { trn("mbr_bios_uefi_recommended") }).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.gpt, false, trn("mbr_bios_uefi_recommended"));
                ui.selectable_value(&mut s.gpt, true, trn("gpt_recent_uefi_disks_2"));
            });
        });
        ui.end_row();
        ui.label(trn("file_system"));
        ui.add_enabled_ui(en, |ui| {
            let names = [trn("exfat_recommended"), "NTFS", "FAT32"];
            egui::ComboBox::from_id_salt("vfs").selected_text(names[s.fs]).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.add_enabled_ui(!(i == 2 && d.total > 33_000_000_000), |ui| ui.selectable_value(&mut s.fs, i, *n));
                }
            });
        });
        ui.end_row();
        ui.label(trn("space_reserved_at_the_end"));
        ui.add_enabled(en, egui::DragValue::new(&mut s.reserve).range(0..=(d.total / 1_000_000 / 2)).speed(256.0).suffix(trn("mb"))).on_hover_text(trn("space_left_at_the_end"));
        ui.end_row();
    });
    ui.checkbox(&mut s.secure_boot, trn("secure_boot_support"));
    ui.checkbox(&mut s.nochk, trn("skip_the_usb_disk_check"));
    ui.checkbox(&mut s.nondest, trn("non_destructive_install_keeps_the")).on_hover_text(trn("needs_at_least_32_mb"));
    if let Some(e) = &s.err {
        ui.add_space(4.0);
        ui.label(RichText::new(e).color(BAD()));
    }
    ui.add_space(8.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        let label = if s.small_ack { trn("install_anyway") } else { trn("install") };
        if theme::primary_button(ui, label, true).clicked() {
            s.err = None;
            if d.total < 1_000_000_000 {
                s.err = Some(crate::tr!("drive_too_small_this_drive", fmt_u(d.total)));
            } else if s.nondest {
                if d.free < 64_000_000 {
                    s.err = Some(crate::tr!("not_enough_space_at_least", fmt_u(d.free)));
                }
            } else if (s.usable().max(0) as u64) < MIN_DATA {
                s.err = Some(crate::tr!(
                    "Espace insuffisant : après la partition système de Ventoy (32 Mo) et l'espace réservé, il ne resterait que {} pour vos ISO (minimum {}).\nRéduisez l'espace réservé.",
                    fmt_u(s.usable().max(0) as u64),
                    fmt_u(MIN_DATA)
                ));
            } else if d.total < 8_000_000_000 && !s.small_ack {
                s.small_ack = true;
                s.err = Some(crate::tr!("small_drive_this_drive_is", fmt_u(d.total)));
            }
            if s.err.is_none() {
                let opts = VentoyOpts {
                    gpt: s.gpt,
                    secure_boot: s.secure_boot,
                    reserve_mb: if s.nondest { 0 } else { s.reserve },
                    nousbcheck: s.nochk,
                    fs: if s.nondest { String::new() } else { ["EXFAT", "NTFS", "FAT32"][s.fs].to_string() },
                    nondest: s.nondest,
                };
                let text = if s.nondest { crate::tr!("install_ventoy_on_without_erasing", d.mountpoint) } else { crate::tr!("erase_and_install_ventoy", d.mountpoint, fmt_u(d.total)) };
                out = Out::Next(Modal::Confirm { title: trn("final_confirmation").into(), text, yes: trn("yes").into(), no: trn("cancel").into(), danger: !s.nondest, act: Act::VentoyInstall(d.clone(), opts), no_act: None });
            }
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

pub struct WipeState {
    drive: Drive,
    disk: i64,
    letter: String,
    fs: usize,
    gpt: bool,
    label: String,
    confirm: String,
}

impl WipeState {
    pub fn new(drive: Drive, disk: i64) -> Self {
        let letter = drive.mountpoint.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        WipeState { drive, disk, letter, fs: 0, gpt: false, label: "USB".into(), confirm: String::new() }
    }
}

fn draw_wipe(ui: &mut egui::Ui, s: &mut WipeState) -> Out {
    let d = s.drive.clone();
    ui.label(RichText::new(crate::tr!("drive", d.mountpoint, if d.label.is_empty() { trn("unnamed_2") } else { &d.label }, fmt_u(d.total))).strong());
    theme::muted(ui, crate::tr!("physical_disk", s.disk));
    ui.add_space(4.0);
    ui.label(RichText::new(trn("all_partitions_and_all_data")).color(BAD()).strong());
    ui.add_space(6.0);
    egui::Grid::new("wipe").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
        ui.label(trn("file_system"));
        let names = crate::wipe::FS;
        egui::ComboBox::from_id_salt("wfs").selected_text(names[s.fs]).show_ui(ui, |ui| {
            for (i, n) in names.iter().enumerate() {
                ui.add_enabled_ui(!(i == 2 && d.total > 33_000_000_000), |ui| ui.selectable_value(&mut s.fs, i, *n));
            }
        });
        ui.end_row();
        ui.label(trn("partition_table"));
        egui::ComboBox::from_id_salt("wstyle").selected_text(if s.gpt { "GPT" } else { trn("mbr_works_everywhere") }).show_ui(ui, |ui| {
            ui.selectable_value(&mut s.gpt, false, trn("mbr_works_everywhere"));
            ui.selectable_value(&mut s.gpt, true, "GPT");
        });
        ui.end_row();
        ui.label(trn("volume_name"));
        ui.text_edit_singleline(&mut s.label);
        ui.end_row();
        ui.label(crate::tr!("to_confirm_type_the_drive", s.letter));
        ui.add(egui::TextEdit::singleline(&mut s.confirm).char_limit(2).desired_width(40.0));
        ui.end_row();
    });
    ui.add_space(8.0);
    let ok = s.confirm.trim().to_uppercase().trim_end_matches(':') == s.letter;
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if ui.add_enabled(ok, egui::Button::new(RichText::new(trn("format_permanently")).color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xB0, 0x30, 0x30))).clicked() {
            out = Out::Next(Modal::Confirm {
                title: trn("final_confirmation").into(),
                text: crate::tr!("permanently_erase_disk_this_cannot", s.disk, d.mountpoint, fmt_u(d.total)),
                yes: trn("erase").into(),
                no: trn("cancel").into(),
                danger: true,
                act: Act::WipeGo { drive: d.clone(), fs: crate::wipe::FS[s.fs].to_string(), label: s.label.clone(), style: if s.gpt { "gpt".into() } else { "mbr".into() } },
                no_act: None,
            });
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

struct IsoRow {
    path: PathBuf,
    name: String,
    folder: String,
    size: u64,
    tool: Option<String>,
    date: String,
    emp: &'static str,
}

pub struct IsoState {
    usb: Arc<UsbState>,
    tools: Vec<Tool>,
    rows: Vec<IsoRow>,
    sel: Vec<bool>,
    total: u64,
    free: u64,
    changed: bool,
    confirm: bool,
    msg: String,
}

impl IsoState {
    pub fn new(usb: Arc<UsbState>, tools: Vec<Tool>) -> Self {
        let mut s = IsoState { usb, tools, rows: vec![], sel: vec![], total: 0, free: 0, changed: false, confirm: false, msg: String::new() };
        s.load();
        s
    }

    fn load(&mut self) {
        self.usb.reload();
        self.usb.refresh();
        let mut files: Vec<(PathBuf, std::fs::Metadata)> = self.usb.isos().into_iter().filter_map(|p| std::fs::metadata(&p).ok().map(|m| (p, m))).collect();
        files.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
        let recs: Vec<(PathBuf, crate::sync::Rec)> = self.usb.records().into_iter().filter_map(|(_, r)| self.usb.path_of(&r).map(|p| (p, r))).collect();
        self.total = 0;
        self.rows.clear();
        for (p, m) in files {
            self.total += m.len();
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let tool = self.tools.iter().find(|t| t.local_rx().map(|r| r.is_match(&name)).unwrap_or(false)).map(|t| t.name.clone());
            let rec = recs.iter().find(|(rp, _)| *rp == p).map(|(_, r)| r);
            let emp = match rec {
                Some(r) if r.verified => trn("official"),
                Some(r) if r.sha256.is_some() => trn("remembered"),
                _ => "—",
            };
            let folder = match p.parent() {
                Some(par) if par == self.usb.root => trn("root").to_string(),
                Some(par) => par.strip_prefix(&self.usb.root).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default(),
                None => String::new(),
            };
            let date = m.modified().ok().map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string()).unwrap_or_default();
            self.rows.push(IsoRow { path: p, name, folder, size: m.len(), tool, date, emp });
        }
        self.sel = vec![false; self.rows.len()];
        self.free = fs_free(&self.usb.root);
        self.confirm = false;
    }

    fn delete_selected(&mut self) {
        let mut errs = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            if self.sel[i] {
                if let Err(e) = std::fs::remove_file(&r.path) {
                    errs.push(crate::tr!("txt", r.name, e));
                }
            }
        }
        self.usb.reload();
        for (tid, rec) in self.usb.records() {
            if self.usb.path_of(&rec).is_none() {
                self.usb.remove_record(&tid);
            }
        }
        self.usb.save();
        self.changed = true;
        self.load();
        self.msg = if errs.is_empty() { String::new() } else { crate::tr!("could_not_delete_2", errs.join(" ; ")) };
    }
}

fn draw_iso(ui: &mut egui::Ui, s: &mut IsoState) -> Out {
    ui.set_min_width(940.0);
    egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("isos").striped(true).num_columns(7).spacing([16.0, 4.0]).show(ui, |ui| {
            ui.label("");
            for h in [trn("file"), trn("folder"), trn("size_2"), trn("catalogue_tool"), trn("modified"), trn("hash")] {
                ui.label(RichText::new(h).color(MUTED()).strong());
            }
            ui.end_row();
            for i in 0..s.rows.len() {
                let r = &s.rows[i];
                ui.checkbox(&mut s.sel[i], "");
                ui.label(&r.name);
                ui.label(&r.folder);
                ui.label(fmt_u(r.size));
                match &r.tool {
                    Some(t) => ui.label(t),
                    None => ui.label(RichText::new(trn("not_in_catalogue")).color(MUTED())),
                };
                ui.label(&r.date);
                ui.label(r.emp);
                ui.end_row();
            }
        });
    });
    theme::muted(ui, crate::tr!("iso_s_used_free_on", s.rows.len(), fmt_u(s.total), fmt_u(s.free)));
    if !s.msg.is_empty() {
        ui.label(RichText::new(&s.msg).color(BAD()));
    }
    let n = s.sel.iter().filter(|b| **b).count();
    let mut out = Out::Keep;
    if s.confirm && n > 0 {
        let size: u64 = s.rows.iter().zip(&s.sel).filter(|(_, b)| **b).map(|(r, _)| r.size).sum();
        let names: Vec<String> = s.rows.iter().zip(&s.sel).filter(|(_, b)| **b).take(12).map(|(r, _)| format!("• {}", r.name)).collect();
        ui.separator();
        ui.label(RichText::new(crate::tr!("permanently_delete_file_s", n, fmt_u(size))).color(BAD()).strong());
        ui.label(names.join("\n") + if n > 12 { "\n…" } else { "" });
        ui.horizontal(|ui| {
            if theme::danger_button(ui, trn("delete")).clicked() {
                s.delete_selected();
            }
            if theme::button(ui, trn("cancel"), true).clicked() {
                s.confirm = false;
            }
        });
    } else {
        ui.horizontal(|ui| {
            if theme::button(ui, trn("delete_selection"), n > 0).clicked() {
                s.confirm = true;
            }
            if theme::button(ui, trn("open_folder"), true).clicked() {
                let dir = s.rows.iter().zip(&s.sel).find(|(_, b)| **b).and_then(|(r, _)| r.path.parent().map(|p| p.to_path_buf())).unwrap_or_else(|| s.usb.root.clone());
                let _ = open::that(dir);
            }
            if theme::button(ui, trn("refresh"), true).clicked() {
                s.load();
            }
            if theme::button(ui, trn("test_in_qemu"), n > 0).clicked() {
                if let Some((r, _)) = s.rows.iter().zip(&s.sel).find(|(_, b)| **b) {
                    out = Out::Act(Act::QemuIso(r.path.clone()));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, trn("close"), true).clicked() {
                    out = Out::Act(Act::IsoClosed { changed: s.changed });
                }
            });
        });
    }
    out
}

pub struct AddIsoState {
    name: String,
    url: String,
    category: String,
    regex: String,
    err: Option<String>,
}

impl AddIsoState {
    pub fn new() -> Self {
        AddIsoState { name: String::new(), url: String::new(), category: trn("other").into(), regex: String::new(), err: None }
    }

    fn build(&self, existing: &[Tool]) -> Result<Tool, String> {
        let name = self.name.trim();
        let url = self.url.trim();
        if name.is_empty() {
            return Err(trn("the_name_is_required").into());
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(trn("the_address_must_start_with").into());
        }
        let regex = self.regex.trim();
        if !regex.is_empty() {
            Rx::new(regex).map_err(|e| crate::tr!("invalid_pattern", e))?;
        }
        let path = url.split(['?', '#']).next().unwrap_or(url);
        let gh = path.strip_prefix("https://github.com/").map(|r| r.trim_end_matches('/').split('/').take(2).collect::<Vec<_>>().join("/")).filter(|r| r.contains('/') && !r.ends_with('/'));
        let source = if let Some(repo) = gh {
            json!({"type": "github", "repo": repo, "asset_regex": if regex.is_empty() { "\\.iso$" } else { regex }})
        } else if path.to_lowercase().ends_with(".iso") && regex.is_empty() {
            json!({"type": "latest", "url": url})
        } else if regex.is_empty() {
            return Err(trn("for_a_web_page_give").into());
        } else {
            json!({"type": "scrape", "page_url": url, "link_regex": regex})
        };
        let mut id: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        id = id.trim_matches('-').to_string();
        if id.is_empty() {
            id = "iso".into();
        }
        let base = id.clone();
        let mut n = 2;
        while existing.iter().any(|t| t.id == id) {
            id = format!("{}-{}", base, n);
            n += 1;
        }
        let cat = if self.category.trim().is_empty() { trn("other") } else { self.category.trim() };
        Tool::from_json(&json!({"id": id, "name": name, "category": cat, "source": source, "checksum": {"type": "none"}})).map_err(|e| e.to_string())
    }
}

fn draw_add_iso(ui: &mut egui::Ui, s: &mut AddIsoState, tools: &[Tool]) -> Out {
    theme::muted(ui, trn("address_of_an_iso_file"));
    ui.add_space(4.0);
    egui::Grid::new("addiso").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label(trn("name"));
        ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(380.0));
        ui.end_row();
        ui.label(trn("address"));
        ui.add(egui::TextEdit::singleline(&mut s.url).desired_width(380.0).hint_text("https://…"));
        ui.end_row();
        ui.label(trn("category_2"));
        ui.add(egui::TextEdit::singleline(&mut s.category).desired_width(380.0));
        ui.end_row();
        ui.label(trn("file_pattern"));
        ui.add(egui::TextEdit::singleline(&mut s.regex).desired_width(380.0).hint_text(trn("optional_for_iso_and_github")));
        ui.end_row();
    });
    if let Some(e) = &s.err {
        ui.label(RichText::new(e).color(BAD()));
    }
    ui.add_space(8.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if theme::primary_button(ui, trn("add"), true).clicked() {
            match s.build(tools) {
                Ok(t) => out = Out::Act(Act::AddTool(t)),
                Err(e) => s.err = Some(e),
            }
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

pub struct ReportState {
    pub title: String,
    pub rows: Vec<CheckResult>,
}

fn draw_report(ui: &mut egui::Ui, s: &ReportState) -> Out {
    ui.set_min_width(1000.0);
    let ok = s.rows.iter().filter(|r| r.ok).count();
    ui.label(RichText::new(crate::tr!("valid_entries", ok, s.rows.len(), if ok == s.rows.len() { String::new() } else { crate::tr!("to_fix_2", s.rows.len() - ok) })).strong());
    let mut rows: Vec<&CheckResult> = s.rows.iter().collect();
    rows.sort_by_key(|r| r.ok);
    egui::ScrollArea::both().max_height(400.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("rep").striped(true).num_columns(7).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["", trn("tool"), trn("version"), trn("size_2"), trn("integrity"), trn("gpg_signature"), trn("details")] {
                ui.label(RichText::new(h).color(MUTED()).strong());
            }
            ui.end_row();
            for r in rows {
                ui.label(RichText::new(if r.ok { "✔" } else { "✖" }).color(if r.ok { OK() } else { BAD() }));
                ui.label(&r.name).on_hover_text(&r.url);
                ui.label(&r.version);
                ui.label(r.size.filter(|s| *s > 0).map(fmt_u).unwrap_or_else(|| "?".into()));
                ui.label(&r.integrity);
                ui.label(if r.gpg.is_empty() { "—" } else { &r.gpg });
                ui.label(&r.detail);
                ui.end_row();
            }
        });
    });
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if theme::button(ui, trn("save_report_json"), true).clicked() {
            if let Some(f) = rfd::FileDialog::new().set_file_name("rapport-catalogue.json").add_filter("JSON", &["json"]).save_file() {
                if let Ok(j) = serde_json::to_string_pretty(&s.rows) {
                    let _ = std::fs::write(f, j);
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::button(ui, trn("close"), true).clicked() {
                out = Out::Close;
            }
        });
    });
    out
}

fn src_templates() -> Vec<(&'static str, Value)> {
    vec![
        (trn("scrape_page_regex"), json!({"type": "scrape", "page_url": "https://exemple.org/download/", "link_regex": "monoutil-(?P<v>\\d+\\.\\d+)-amd64\\.iso"})),
        (trn("scrape_version_folder_then_file"), json!({"type": "scrape", "page_url": "https://exemple.org/iso/", "dir_regex": "href=\"(?P<d>(?P<v>\\d+(?:\\.\\d+)*)/)\"", "link_regex": "monoutil-(?P<v>\\d+(?:\\.\\d+)*)\\.iso"})),
        (trn("github_latest_release"), json!({"type": "github", "repo": "proprietaire/depot", "asset_regex": "\\.iso$"})),
        (trn("latest_url_version_date"), json!({"type": "latest", "url": "https://exemple.org/latest.iso"})),
        (trn("fixed_url"), json!({"type": "static", "version": "1.0", "url": "https://exemple.org/fichier.iso"})),
        ("Windows (Fido)", json!({"type": "fido", "win": "Windows 11", "rel": "Latest", "lang": "French", "arch": "x64"})),
        (trn("manual_download"), json!({"type": "manual", "page_url": "https://exemple.org/"})),
    ]
}

fn ck_templates() -> Vec<(&'static str, Value)> {
    vec![
        (trn("none_hash_remembered_at_first"), json!({"type": "none"})),
        (trn("sha256_sums_file"), json!({"type": "sums_file", "url_template": "{base}SHA256SUMS"})),
        (trn("sha256_sums_gpg_signature"), json!({"type": "sums_file", "url_template": "{base}SHA256SUMS", "gpg": {"sig_url_template": "{base}SHA256SUMS.gpg", "fingerprints": ["EMPREINTE_DE_LA_CLE_40_HEX"]}})),
        (trn("sha256_file_next_to_the"), json!({"type": "sidecar", "url_template": "{url}.sha256"})),
        (trn("fixed_sha256"), json!({"type": "static", "sha256": ""})),
        (trn("fixed_md5"), json!({"type": "static_md5", "md5": ""})),
    ]
}

fn src_need(t: &str) -> Option<&'static [&'static str]> {
    Some(match t {
        "scrape" => &["page_url", "link_regex"],
        "github" => &["repo", "asset_regex"],
        "latest" => &["url"],
        "static" => &["url", "version"],
        "fido" => &["win"],
        "manual" => &["page_url"],
        _ => return None,
    })
}

pub struct CatalogState {
    tools: Vec<Tool>,
    row: usize,
    name: String,
    id: String,
    cat: String,
    zip: bool,
    local: String,
    notes: String,
    src: String,
    ck: String,
    msg: String,
    cats: Vec<String>,
    confirm_reset: bool,
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

impl CatalogState {
    pub fn new(tools: &[Tool]) -> Self {
        let mut cats: Vec<String> = tools.iter().map(|t| t.category.clone()).collect();
        cats.push(trn("other").into());
        cats.sort();
        cats.dedup();
        let mut s = CatalogState { tools: tools.to_vec(), row: 0, name: String::new(), id: String::new(), cat: String::new(), zip: false, local: String::new(), notes: String::new(), src: String::new(), ck: String::new(), msg: String::new(), cats, confirm_reset: false };
        s.fill();
        s
    }

    fn fill(&mut self) {
        let Some(t) = self.tools.get(self.row) else {
            self.name.clear();
            self.id.clear();
            self.src.clear();
            self.ck.clear();
            return;
        };
        self.name = t.name.clone();
        self.id = t.id.clone();
        self.cat = t.category.clone();
        self.zip = t.archive.as_deref() == Some("zip");
        self.local = t.local_regex_user.clone().unwrap_or_default();
        self.notes = t.notes.clone();
        self.src = pretty(&t.source);
        self.ck = pretty(&t.checksum);
        self.msg.clear();
    }

    fn collect(&self) -> Result<Tool, String> {
        let (name, id) = (self.name.trim(), self.id.trim());
        if name.is_empty() {
            return Err(trn("the_name_is_required").into());
        }
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err(trn("identifier_lowercase_letters_digits_and").into());
        }
        if self.tools.iter().enumerate().any(|(i, t)| i != self.row && t.id == id) {
            return Err(trn("identifier_already_in_use").into());
        }
        let src: Value = serde_json::from_str(&self.src).map_err(|e| crate::tr!("invalid_json", e))?;
        let ck: Value = serde_json::from_str(&self.ck).map_err(|e| crate::tr!("invalid_json", e))?;
        let typ = src.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let need = src_need(typ).ok_or_else(|| trn("source_type_must_be_scrape").to_string())?;
        let miss: Vec<&&str> = need.iter().filter(|k| src.get(**k).is_none()).collect();
        if !miss.is_empty() {
            return Err(crate::tr!("source_missing_field_s", miss.iter().map(|s| **s).collect::<Vec<_>>().join(", ")));
        }
        for k in ["link_regex", "dir_regex", "asset_regex"] {
            if let Some(p) = src.get(k).and_then(|v| v.as_str()) {
                Rx::new(p).map_err(|e| crate::tr!("invalid_regex", k, e))?;
            }
        }
        let local = self.local.trim();
        if !local.is_empty() {
            Rx::new(local).map_err(|e| crate::tr!("invalid_local_regex", e))?;
        }
        let mut d = json!({"id": id, "name": name, "category": if self.cat.trim().is_empty() { trn("other") } else { self.cat.trim() }, "source": src, "checksum": ck, "notes": self.notes.trim()});
        if self.zip {
            d["archive"] = json!("zip");
        }
        if !local.is_empty() {
            d["local_regex"] = json!(local);
        }
        Tool::from_json(&d).map_err(|e| e.to_string())
    }

    fn commit(&mut self, silent: bool) -> bool {
        if self.row >= self.tools.len() {
            return true;
        }
        match self.collect() {
            Ok(t) => {
                self.tools[self.row] = t;
                if !silent {
                    self.msg = trn("entry_updated_remember_to_save").into();
                }
                true
            }
            Err(e) => {
                if !silent {
                    self.msg = format!("✖ {}", e);
                }
                false
            }
        }
    }

    fn select(&mut self, i: usize) {
        if i != self.row {
            self.commit(true);
            self.row = i;
            self.fill();
        }
    }

    pub fn on_test(&mut self, r: &CheckResult) {
        self.msg = crate::tr!(
            "{} {}\nVersion : {}   Taille : {}   Intégrité : {}   GPG : {}\n{}",
            if r.ok { "✔" } else { "✖" },
            r.detail,
            if r.version.is_empty() { "—" } else { &r.version },
            r.size.filter(|s| *s > 0).map(fmt_u).unwrap_or_else(|| "?".into()),
            r.integrity,
            if r.gpg.is_empty() { "—" } else { &r.gpg },
            r.url
        );
    }
}

fn tpl_row(ui: &mut egui::Ui, label: &str, id: &str, tpls: &[(&'static str, Value)], target: &mut String) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(id).selected_text(trn("insert_a_template")).show_ui(ui, |ui| {
                for (n, v) in tpls {
                    if ui.selectable_label(false, *n).clicked() {
                        *target = pretty(v);
                    }
                }
            });
        });
    });
}

fn draw_catalog(ui: &mut egui::Ui, s: &mut CatalogState, engine: &crate::engine::Engine) -> Out {
    let mut out = Out::Keep;
    ui.set_min_size(vec2(1000.0, 600.0));
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(280.0);
            egui::ScrollArea::vertical().id_salt("catlist").max_height(470.0).auto_shrink([false, false]).show(ui, |ui| {
                let mut pick = None;
                for (i, t) in s.tools.iter().enumerate() {
                    if ui.selectable_label(i == s.row, format!("{}  ·  {}", t.name, t.category)).clicked() {
                        pick = Some(i);
                    }
                }
                if let Some(i) = pick {
                    s.select(i);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if theme::button(ui, trn("new_entry"), true).clicked() {
                    s.commit(true);
                    let mut n = 1;
                    while s.tools.iter().any(|t| t.id == format!("nouveau-{}", n)) {
                        n += 1;
                    }
                    let d = json!({"id": format!("nouveau-{}", n), "name": trn("new_tool"), "category": trn("other"), "source": src_templates()[0].1.clone(), "checksum": {"type": "none"}});
                    if let Ok(t) = Tool::from_json(&d) {
                        s.tools.push(t);
                        s.row = s.tools.len() - 1;
                        s.fill();
                    }
                }
                if theme::button(ui, trn("duplicate"), !s.tools.is_empty()).clicked() && s.commit(false) {
                    let mut d = s.tools[s.row].to_json();
                    d["id"] = json!(format!("{}-copie", s.tools[s.row].id));
                    d["name"] = json!(crate::tr!("copy_2", s.tools[s.row].name));
                    if let Ok(t) = Tool::from_json(&d) {
                        s.tools.push(t);
                        s.row = s.tools.len() - 1;
                        s.fill();
                    }
                }
                if theme::button(ui, trn("delete"), !s.tools.is_empty()).clicked() {
                    s.tools.remove(s.row);
                    s.row = s.row.min(s.tools.len().saturating_sub(1));
                    s.fill();
                }
            });
            if s.confirm_reset {
                ui.label(theme::warn_text(trn("delete_all_your_catalogue_changes")));
                ui.horizontal(|ui| {
                    if theme::danger_button(ui, trn("restore")).clicked() {
                        out = Out::Act(Act::CatalogReset);
                    }
                    if theme::button(ui, trn("cancel"), true).clicked() {
                        s.confirm_reset = false;
                    }
                });
            } else if theme::button(ui, trn("restore_the_original_catalogue"), true).clicked() {
                s.confirm_reset = true;
            }
        });
        ui.vertical(|ui| {
            ui.set_min_width(680.0);
            egui::Grid::new("catform").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(trn("name"));
                ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(trn("category_2"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.cat).desired_width(260.0));
                    egui::ComboBox::from_id_salt("catcat").selected_text("▼").width(30.0).show_ui(ui, |ui| {
                        for c in s.cats.clone() {
                            if ui.selectable_label(false, &c).clicked() {
                                s.cat = c;
                            }
                        }
                    });
                });
                ui.end_row();
                ui.label(trn("identifier"));
                ui.add(egui::TextEdit::singleline(&mut s.id).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(trn("archive"));
                egui::ComboBox::from_id_salt("catarch").selected_text(if s.zip { "zip" } else { "(aucune)" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.zip, false, "(aucune)");
                    ui.selectable_value(&mut s.zip, true, "zip");
                });
                ui.end_row();
                ui.label(trn("local_files_regex"));
                ui.add(egui::TextEdit::singleline(&mut s.local).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(trn("notes"));
                ui.add(egui::TextEdit::singleline(&mut s.notes).desired_width(f32::INFINITY));
                ui.end_row();
            });
            tpl_row(ui, trn("source_json"), "tplsrc", &src_templates(), &mut s.src);
            ui.add(egui::TextEdit::multiline(&mut s.src).code_editor().desired_rows(8).desired_width(f32::INFINITY));
            tpl_row(ui, trn("integrity_check_json"), "tplck", &ck_templates(), &mut s.ck);
            ui.add(egui::TextEdit::multiline(&mut s.ck).code_editor().desired_rows(6).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if theme::button(ui, trn("apply_to_entry"), true).clicked() {
                    s.commit(false);
                }
                if theme::button(ui, trn("test_this_entry"), true).clicked() {
                    match s.collect() {
                        Ok(t) => {
                            s.msg = trn("testing_resolution_link_hash_signature").into();
                            engine.test_tool(t);
                        }
                        Err(e) => s.msg = format!("✖ {}", e),
                    }
                }
            });
            ui.label(RichText::new(&s.msg).color(MUTED()));
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        if theme::primary_button(ui, trn("save_catalogue"), true).clicked() && s.commit(false) {
            out = Out::Act(Act::CatalogSave(s.tools.clone()));
        }
        if theme::button(ui, trn("export"), true).clicked() && s.commit(false) {
            if let Some(f) = rfd::FileDialog::new().set_file_name("catalogue-rescueforge.json").add_filter("JSON", &["json"]).save_file() {
                let doc = json!({"schema": 2, "iso_dir": "ISO", "tools": s.tools.iter().map(|t| t.to_json()).collect::<Vec<_>>()});
                s.msg = match std::fs::write(&f, serde_json::to_string_pretty(&doc).unwrap_or_default()) {
                    Ok(()) => crate::tr!("catalogue_exported", f.display()),
                    Err(e) => crate::tr!("export_failed", e),
                };
            }
        }
        if theme::button(ui, trn("import"), true).clicked() {
            if let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                match crate::catalog::load_catalog(Some(&f.to_string_lossy())) {
                    Ok((_, imported)) => {
                        let n = imported.len();
                        for t in imported {
                            match s.tools.iter().position(|x| x.id == t.id) {
                                Some(i) => s.tools[i] = t,
                                None => s.tools.push(t),
                            }
                        }
                        s.row = s.row.min(s.tools.len().saturating_sub(1));
                        s.fill();
                        s.msg = crate::tr!("entr_ies_imported_remember_to", n);
                    }
                    Err(e) => s.msg = crate::tr!("import_failed", e),
                }
            }
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

pub struct PersistItem {
    tool_id: String,
    name: String,
    image_rel: String,
    flavour: crate::persistence::Flavour,
    exists: bool,
}

pub struct PersistState {
    items: Vec<PersistItem>,
    sel: usize,
    size_mb: u64,
    free: u64,
}

impl PersistState {
    pub fn new(usb: &UsbState, tools: &[Tool]) -> Self {
        usb.reload();
        usb.refresh();
        let items = tools
            .iter()
            .filter_map(|t| {
                let fl = crate::persistence::flavour(&t.id)?;
                let rec = usb.local_info(t)?;
                let p = usb.path_of(&rec)?;
                let image_rel = p.strip_prefix(&usb.root).ok()?.to_string_lossy().replace('\\', "/");
                let exists = usb.root.join(crate::persistence::backend_rel(&t.id)).is_file();
                Some(PersistItem { tool_id: t.id.clone(), name: t.name.clone(), image_rel, flavour: fl, exists })
            })
            .collect();
        PersistState { items, sel: 0, size_mb: 4096, free: fs_free(&usb.root) }
    }
}

fn draw_persist(ui: &mut egui::Ui, s: &mut PersistState) -> Out {
    ui.set_min_width(520.0);
    ui.label(trn("a_persistence_file_keeps_your"));
    ui.add_space(6.0);
    let mut out = Out::Keep;
    if s.items.is_empty() {
        theme::muted(ui, trn("no_compatible_iso_on_the_drive"));
        if theme::button(ui, trn("close"), true).clicked() {
            out = Out::Close;
        }
        return out;
    }
    s.sel = s.sel.min(s.items.len() - 1);
    egui::Grid::new("persist").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("ISO");
        egui::ComboBox::from_id_salt("persist_iso").selected_text(s.items[s.sel].name.clone()).show_ui(ui, |ui| {
            for i in 0..s.items.len() {
                let n = s.items[i].name.clone();
                ui.selectable_value(&mut s.sel, i, n);
            }
        });
        ui.end_row();
        ui.label(trn("size_2"));
        egui::ComboBox::from_id_salt("persist_size").selected_text(fmt_u(s.size_mb << 20)).show_ui(ui, |ui| {
            for mb in [512u64, 1024, 2048, 4096, 8192, 16384, 32768] {
                ui.selectable_value(&mut s.size_mb, mb, fmt_u(mb << 20));
            }
        });
        ui.end_row();
    });
    let it = &s.items[s.sel];
    ui.add_space(4.0);
    theme::muted(ui, crate::tr!("persistence_volume_label", it.flavour.label()));
    if it.exists {
        ui.label(RichText::new(trn("a_persistence_file_already_exists")).color(GOLD()));
    }
    let fits = (s.size_mb << 20) + (64 << 20) <= s.free;
    if !fits {
        ui.label(RichText::new(crate::tr!("not_enough_space_on", fmt_u(s.free))).color(BAD()));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::primary_button(ui, if it.exists { trn("recreate_erases_the_data") } else { trn("persistence_create") }, fits).clicked() {
            out = Out::Act(Act::PersistAsk { tool_id: it.tool_id.clone(), name: it.name.clone(), image_rel: it.image_rel.clone(), size_mb: s.size_mb, exists: it.exists });
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

pub struct BootState {
    image: Option<PathBuf>,
    mode: usize,
    icons: bool,
    dim: bool,
    installed: bool,
}

impl BootState {
    pub fn new(root: &std::path::Path) -> Self {
        BootState { image: None, mode: 0, icons: true, dim: true, installed: crate::bootscreen::installed(root) }
    }
}

fn draw_boot(ui: &mut egui::Ui, s: &mut BootState) -> Out {
    ui.set_min_width(520.0);
    ui.label(trn("replace_the_ventoy_boot_menu_background"));
    ui.add_space(6.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if theme::button(ui, trn("choose_an_image"), true).clicked() {
            if let Some(f) = rfd::FileDialog::new().add_filter(trn("images"), &["png", "jpg", "jpeg", "webp", "bmp"]).pick_file() {
                s.image = Some(f);
            }
        }
        match &s.image {
            Some(p) => ui.label(p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            None => ui.label(RichText::new(trn("no_image_plain_background")).color(MUTED())),
        };
        if s.image.is_some() && theme::button(ui, trn("remove"), true).clicked() {
            s.image = None;
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(trn("resolution"));
        egui::ComboBox::from_id_salt("boot_mode").selected_text(crate::bootscreen::MODES[s.mode]).show_ui(ui, |ui| {
            for (i, m) in crate::bootscreen::MODES.iter().enumerate() {
                ui.selectable_value(&mut s.mode, i, *m);
            }
        });
    });
    ui.checkbox(&mut s.icons, trn("show_the_logos_next_to_the_isos"));
    ui.checkbox(&mut s.dim, trn("darken_the_image_to_keep_the_menu_readable"));
    ui.add_space(4.0);
    theme::muted(ui, trn("untested_on_real_hardware_the_default_menu_comes_back_with_restore"));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::primary_button(ui, trn("apply"), true).clicked() {
            out = Out::Act(Act::BootApply { image: s.image.clone(), mode: crate::bootscreen::MODES[s.mode].to_string(), icons: s.icons, dim: s.dim });
        }
        if theme::button(ui, trn("restore_the_default_menu"), s.installed).clicked() {
            out = Out::Act(Act::BootReset);
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

pub struct HealthState {
    drive: Drive,
    full: bool,
}

impl HealthState {
    pub fn new(drive: Drive) -> Self {
        HealthState { drive, full: false }
    }
    fn bytes(&self) -> u64 {
        let free = fs_free(std::path::Path::new(&self.drive.mountpoint)).min(self.drive.total).saturating_sub(64 << 20);
        if self.full {
            free
        } else {
            free.min(1 << 30)
        }
    }
}

fn draw_health(ui: &mut egui::Ui, s: &mut HealthState) -> Out {
    ui.set_min_width(460.0);
    ui.label(crate::tr!("the_test_writes_random_data", s.drive.mountpoint));
    ui.add_space(6.0);
    ui.radio_value(&mut s.full, false, trn("quick_test_1_gb_at"));
    ui.radio_value(&mut s.full, true, trn("full_test_all_free_space"));
    ui.add_space(4.0);
    let b = s.bytes();
    theme::muted(ui, crate::tr!("amount_tested", fmt_u(b)));
    ui.add_space(8.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if theme::primary_button(ui, trn("start_test"), b >= 1 << 20).clicked() {
            out = Out::Act(Act::HealthGo(b));
        }
        if theme::button(ui, trn("cancel"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

fn draw_task(ui: &mut egui::Ui, text: &str, done: u64, total: u64) -> Out {
    ui.set_min_width(460.0);
    ui.label(text);
    ui.add_space(6.0);
    let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
    theme::bar(ui, frac, &format!("{} / {}", fmt_u(done), fmt_u(total)), 440.0, 18.0);
    ui.add_space(8.0);
    let mut out = Out::Keep;
    if theme::button(ui, trn("cancel"), true).clicked() {
        out = Out::Act(Act::CancelTask);
    }
    out
}

pub struct CompareState {
    drives: Vec<Drive>,
    a: usize,
    b: usize,
    iso_dir: String,
    entries: Vec<Entry>,
    del: bool,
    err: String,
}

impl CompareState {
    pub fn new(drives: Vec<Drive>, a: usize, iso_dir: String) -> Self {
        let b = (0..drives.len()).find(|i| *i != a).unwrap_or(a);
        let mut s = CompareState { drives, a, b, iso_dir, entries: vec![], del: false, err: String::new() };
        s.rescan();
        s
    }
    fn rescan(&mut self) {
        self.err.clear();
        self.entries = if self.a == self.b { vec![] } else { compare::scan(&self.drives[self.a].mountpoint, &self.drives[self.b].mountpoint, &self.iso_dir) };
    }
}

fn drive_combo(ui: &mut egui::Ui, id: &str, drives: &[Drive], cur: &mut usize) -> bool {
    let before = *cur;
    egui::ComboBox::from_id_salt(id).width(330.0).selected_text(drives[*cur].display()).show_ui(ui, |ui| {
        for (i, d) in drives.iter().enumerate() {
            ui.selectable_value(cur, i, d.display());
        }
    });
    before != *cur
}

fn draw_compare(ui: &mut egui::Ui, s: &mut CompareState) -> Out {
    ui.set_min_width(760.0);
    let mut changed = false;
    egui::Grid::new("cmpd").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label(trn("source"));
        changed |= drive_combo(ui, "cmpa", &s.drives, &mut s.a);
        ui.end_row();
        ui.label(trn("destination"));
        changed |= drive_combo(ui, "cmpb", &s.drives, &mut s.b);
        if theme::button(ui, trn("swap"), true).clicked() {
            std::mem::swap(&mut s.a, &mut s.b);
            changed = true;
        }
        ui.end_row();
    });
    if changed {
        s.rescan();
    }
    if s.a == s.b {
        ui.label(theme::warn_text(trn("choose_two_different_drives")));
    }
    let count = |d: Diff| s.entries.iter().filter(|e| e.diff == d).count();
    let (copy, freed) = compare::needed(&s.entries, s.del);
    theme::muted(ui, crate::tr!("identical_to_copy_with_a", count(Diff::Same), count(Diff::OnlySrc), count(Diff::Size), count(Diff::OnlyDst), fmt_u(copy)));
    ui.add_space(4.0);
    egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("cmpr").striped(true).num_columns(4).spacing([16.0, 4.0]).show(ui, |ui| {
            for h in [trn("file"), trn("source_2"), trn("destination_2"), trn("state")] {
                ui.label(RichText::new(h).color(MUTED()).strong());
            }
            ui.end_row();
            for e in &s.entries {
                let (txt, col) = match e.diff {
                    Diff::Same => (trn("identical"), OK()),
                    Diff::OnlySrc => (trn("to_copy"), ACCENT()),
                    Diff::Size => (trn("to_replace"), GOLD()),
                    Diff::OnlyDst => (trn("not_on_the_source"), MUTED()),
                };
                ui.label(&e.rel);
                ui.label(e.src.map(fmt_u).unwrap_or_else(|| "—".into()));
                ui.label(e.dst.map(fmt_u).unwrap_or_else(|| "—".into()));
                ui.label(RichText::new(txt).color(col));
                ui.end_row();
            }
        });
    });
    ui.add_space(4.0);
    ui.checkbox(&mut s.del, trn("delete_from_the_destination_the"));
    if !s.err.is_empty() {
        ui.label(RichText::new(&s.err).color(BAD()));
    }
    ui.add_space(6.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        let todo = copy > 0 || (s.del && s.entries.iter().any(|e| e.diff == Diff::OnlyDst));
        if theme::primary_button(ui, trn("synchronise"), s.a != s.b && todo).clicked() {
            let (src, dst) = (s.drives[s.a].clone(), s.drives[s.b].clone());
            let free = fs_free(std::path::Path::new(&dst.mountpoint)).min(dst.total);
            if copy > free + freed {
                s.err = crate::tr!("not_enough_space_on_missing", dst.mountpoint, fmt_u(copy - free - freed));
            } else {
                let text = crate::tr!("copy_from_to", fmt_u(copy), src.mountpoint, dst.mountpoint, if s.del { trn("and_delete_the_isos_missing") } else { "" });
                out = Out::Next(Modal::Confirm { title: trn("synchronise_the_drives").into(), text, yes: trn("synchronise").into(), no: trn("cancel").into(), danger: s.del, act: Act::SyncDrives { src, dst, entries: s.entries.clone(), del: s.del }, no_act: None });
            }
        }
        if theme::button(ui, trn("close"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

pub struct CommunityState {
    url: String,
    status: String,
    loading: bool,
    items: Vec<(Tool, bool, bool)>,
}

impl CommunityState {
    pub fn new(url: String) -> Self {
        CommunityState { url, status: String::new(), loading: false, items: vec![] }
    }
    pub fn set(&mut self, r: Result<Vec<Tool>, String>, local: &[Tool]) {
        self.loading = false;
        match r {
            Err(e) => self.status = format!("✖ {}", e),
            Ok(remote) => {
                self.items = remote
                    .into_iter()
                    .filter_map(|t| match local.iter().find(|l| l.id == t.id) {
                        None => Some((t, true, true)),
                        Some(l) if l.to_json() != t.to_json() => Some((t, false, false)),
                        _ => None,
                    })
                    .collect();
                self.status = if self.items.is_empty() { trn("your_catalogue_is_already_up").into() } else { crate::tr!("new_or_modified_entr_ies", self.items.len()) };
            }
        }
    }
}

fn draw_community(ui: &mut egui::Ui, s: &mut CommunityState) -> Out {
    ui.set_min_width(680.0);
    ui.label(trn("address_of_a_catalogue_in"));
    ui.add(egui::TextEdit::singleline(&mut s.url).desired_width(660.0));
    ui.add_space(4.0);
    let mut out = Out::Keep;
    ui.horizontal(|ui| {
        if theme::primary_button(ui, trn("fetch"), !s.loading && !s.url.trim().is_empty()).clicked() {
            s.loading = true;
            s.status = trn("downloading").into();
            out = Out::Act(Act::CommunityFetch(s.url.trim().to_string()));
        }
        theme::muted(ui, &s.status);
    });
    if !s.items.is_empty() {
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
            for (t, is_new, sel) in &mut s.items {
                ui.horizontal(|ui| {
                    ui.checkbox(sel, "");
                    ui.label(RichText::new(&t.name).strong());
                    ui.label(RichText::new(if *is_new { trn("new") } else { trn("modified_2") }).color(if *is_new { OK() } else { GOLD() }));
                    theme::muted(ui, &t.category);
                });
            }
        });
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let n = s.items.iter().filter(|i| i.2).count();
        if theme::primary_button(ui, trn("add_update_the_selection"), n > 0).clicked() {
            out = Out::Act(Act::AddTools(s.items.iter().filter(|i| i.2).map(|i| i.0.clone()).collect()));
        }
        if theme::button(ui, trn("close"), true).clicked() {
            out = Out::Close;
        }
    });
    out
}

impl App {
    pub fn draw_modal(&mut self, ctx: &egui::Context) {
        let Some(mut m) = self.modal.take() else { return };
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("modal_dim")).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
            ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(150));
        });
        let title = match &m {
            Modal::Info { title, .. } | Modal::Confirm { title, .. } => title.clone(),
            Modal::Summary(_) => trn("summary").into(),
            Modal::VentoyOpts(_) => trn("ventoy_installation_options").into(),
            Modal::Wipe(_) => trn("reset_the_drive_uninstall_ventoy").into(),
            Modal::Iso(_) => trn("iso_manager_2").into(),
            Modal::Report(r) => r.title.clone(),
            Modal::Catalog(_) => trn("catalogue_editor").into(),
            Modal::RufusManual { .. } => trn("iso_to_download").into(),
            Modal::AddIso(_) => trn("add_an_iso_to_the").into(),
            Modal::Health(_) => trn("drive_health_check").into(),
            Modal::Task { title, .. } => title.clone(),
            Modal::Compare(_) => trn("compare_synchronise_two_drives").into(),
            Modal::Community(_) => trn("community_catalogue_2").into(),
            Modal::Persist(_) => trn("persistence").into(),
            Modal::Boot(_) => trn("boot_screen").into(),
        };
        let mut out = Out::Keep;
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new(RichText::new(title).strong().color(ACCENT()))
            .order(Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .max_width((screen.width() - 40.0).max(400.0))
            .show(ctx, |ui| {
                ui.set_max_width((screen.width() - 80.0).max(380.0));
                match &mut m {
                    Modal::Info { text, error, .. } => {
                        ui.set_min_width(380.0);
                        ui.label(if *error { RichText::new(text.as_str()).color(BAD()) } else { RichText::new(text.as_str()) });
                        ui.add_space(8.0);
                        if theme::primary_button(ui, "OK", true).clicked() {
                            out = Out::Close;
                        }
                    }
                    Modal::Confirm { text, yes, no, danger, act, no_act, .. } => {
                        ui.set_min_width(380.0);
                        ui.label(text.as_str());
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            let y = if *danger { theme::danger_button(ui, yes) } else { theme::primary_button(ui, yes, true) };
                            if y.clicked() {
                                out = Out::Act(act.clone());
                            }
                            if theme::button(ui, no, true).clicked() {
                                out = match no_act {
                                    Some(a) => Out::Act(a.clone()),
                                    None => Out::Close,
                                };
                            }
                        });
                    }
                    Modal::Summary(s) => out = draw_summary(ui, s),
                    Modal::VentoyOpts(s) => {
                        ui.set_min_width(480.0);
                        out = draw_ventoy_opts(ui, s);
                    }
                    Modal::Wipe(s) => {
                        ui.set_min_width(520.0);
                        out = draw_wipe(ui, s);
                    }
                    Modal::Iso(s) => out = draw_iso(ui, s),
                    Modal::Report(s) => out = draw_report(ui, s),
                    Modal::Catalog(s) => out = draw_catalog(ui, s, &self.engine),
                    Modal::AddIso(s) => {
                        ui.set_min_width(520.0);
                        out = draw_add_iso(ui, s, &self.tools);
                    }
                    Modal::Health(s) => out = draw_health(ui, s),
                    Modal::Task { text, done, total, .. } => out = draw_task(ui, text, *done, *total),
                    Modal::Compare(s) => out = draw_compare(ui, s),
                    Modal::Community(s) => out = draw_community(ui, s),
                    Modal::Persist(s) => out = draw_persist(ui, s),
                    Modal::Boot(s) => out = draw_boot(ui, s),
                    Modal::RufusManual { tool_id } => {
                        ui.set_min_width(420.0);
                        let name = self.tools.iter().find(|t| t.id == *tool_id).map(|t| t.name.clone()).unwrap_or_default();
                        ui.label(crate::tr!("cannot_be_downloaded_automatically_open", name));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if theme::primary_button(ui, trn("open_page"), true).clicked() {
                                out = Out::Act(Act::RufusManualBox { tool_id: format!("page:{}", tool_id) });
                            }
                            if theme::button(ui, trn("pick_a_local_iso"), true).clicked() {
                                out = Out::Act(Act::RufusLaunchLocal { path: PathBuf::new(), tool_id: Some(tool_id.clone()) });
                            }
                            if theme::button(ui, trn("close"), true).clicked() {
                                out = Out::Close;
                            }
                        });
                    }
                }
            });
        if esc && matches!(out, Out::Keep) && !matches!(m, Modal::Task { .. }) {
            out = match &m {
                Modal::Iso(s) => Out::Act(Act::IsoClosed { changed: s.changed }),
                _ => Out::Close,
            };
        }
        match out {
            Out::Keep => {
                if self.modal.is_none() {
                    self.modal = Some(m);
                }
            }
            Out::Close => {}
            Out::Next(n) => self.modal = Some(n),
            Out::Act(a) => {
                if matches!(a, Act::CommunityFetch(_) | Act::CancelTask) {
                    self.modal = Some(m);
                }
                self.run_act(a)
            }
        }
    }

    fn run_act(&mut self, a: Act) {
        match a {
            Act::DeleteIso(t) => self.do_delete_iso(&t),
            Act::VentoyUpdate => {
                if let Some(d) = self.drive() {
                    self.engine.ventoy(d, true, VentoyOpts::default());
                }
            }
            Act::VentoyInstall(d, o) => self.engine.ventoy(d, false, o),
            Act::WipeGo { drive, fs, label, style } => self.engine.wipe(drive, fs, label, style),
            Act::StartDownloads(items) => self.do_start(items),
            Act::IsoClosed { changed } => {
                if changed {
                    self.refresh_drives(true);
                    if self.cfg.ventoy_json_auto && self.drive().map(|d| d.has_ventoy()).unwrap_or(false) {
                        self.on_json(true);
                    }
                }
            }
            Act::CatalogSave(t) => self.after_catalog(Some(t), false),
            Act::CatalogReset => self.after_catalog(None, true),
            Act::RufusUseFound { tool_id, path } => self.rufus_use_local(path, Some(tool_id)),
            Act::RufusManualBox { tool_id } => {
                if let Some(id) = tool_id.strip_prefix("page:") {
                    self.rufus_manual_page(id);
                    self.modal = Some(Modal::RufusManual { tool_id: id.to_string() });
                } else {
                    self.modal = Some(Modal::RufusManual { tool_id });
                }
            }
            Act::RufusLaunchLocal { path, tool_id } => {
                if path.as_os_str().is_empty() {
                    self.rufus_pick_local(tool_id);
                } else {
                    self.rufus_launch_local(path, tool_id);
                }
            }
            Act::RufusStart { tool_id } => self.rufus_do_start(&tool_id),
            Act::RufusDone { tool, name, version } => self.rufus_done(tool, name, version),
            Act::AddTool(t) => {
                let mut tools = self.tools.clone();
                tools.push(t);
                self.after_catalog(Some(tools), false);
            }
            Act::SelfUpdate(info) => {
                if self.busy {
                    self.info(trn("update"), trn("operations_are_in_progress_try"), false);
                } else {
                    self.engine.self_update(info);
                }
            }
            Act::OpenUrl(u) => {
                let _ = open::that(u);
            }
            Act::QemuIso(p) => self.qemu_iso(&p),
            Act::HealthGo(bytes) => {
                if let Some(d) = self.drive() {
                    self.engine.health(d.mountpoint, bytes);
                }
            }
            Act::SyncDrives { src, dst, entries, del } => self.engine.sync_drives(src.mountpoint, dst.mountpoint, self.iso_dir.clone(), entries, del),
            Act::CopyFiles(files) => self.copy_files(files),
            Act::PersistAsk { tool_id, name, image_rel, size_mb, exists } => {
                let go = Act::PersistGo { tool_id, image_rel, size_mb };
                if exists {
                    self.modal = Some(Modal::Confirm { title: trn("persistence").into(), text: crate::tr!("replace_the_persistence_file_of", name), yes: trn("erase").into(), no: trn("cancel").into(), danger: true, act: go, no_act: None });
                } else {
                    self.run_act(go);
                }
            }
            Act::BootApply { image, mode, icons, dim } => {
                if let Some(usb) = self.usb.clone() {
                    let o = crate::bootscreen::Options { image, gfxmode: mode, icons, dim };
                    match crate::bootscreen::apply(&usb, &self.tools, &o) {
                        Ok(n) => self.info(trn("boot_screen"), &crate::tr!("boot_screen_applied", n), false),
                        Err(e) => self.info(trn("boot_screen"), &e, true),
                    }
                }
            }
            Act::BootReset => {
                if let Some(usb) = self.usb.clone() {
                    match crate::bootscreen::reset(&usb, &self.tools) {
                        Ok(()) => self.info(trn("boot_screen"), trn("default_menu_restored"), false),
                        Err(e) => self.info(trn("boot_screen"), &e, true),
                    }
                }
            }
            Act::PersistGo { tool_id, image_rel, size_mb } => {
                if let (Some(usb), Some(fl)) = (self.usb.clone(), crate::persistence::flavour(&tool_id)) {
                    self.engine.persistence(usb.root.clone(), tool_id, image_rel, size_mb, fl);
                }
            }
            Act::CancelTask => self.engine.pause("__task__"),
            Act::CommunityFetch(url) => {
                self.cfg.community_url = url.clone();
                self.save_cfg();
                self.engine.fetch_community(url);
            }
            Act::AddTools(items) => {
                let mut tools = self.tools.clone();
                for t in items {
                    match tools.iter().position(|x| x.id == t.id) {
                        Some(i) => tools[i] = t,
                        None => tools.push(t),
                    }
                }
                self.after_catalog(Some(tools), false);
            }
        }
    }
}

