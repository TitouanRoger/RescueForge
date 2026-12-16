use crate::catalog::{app_dir, load_catalog, Release, Tool};
use crate::engine::{Engine, Event};
use crate::http::Http;
use crate::i18n::trn;
use crate::linkcheck::check_all;
use crate::sync::{fs_free, status, UsbState};
use crate::usb::{list_drives, Drive};
use clap::Parser;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc};

#[derive(Parser, Debug)]
#[command(name = "rescueforge", about = trn("rescueforge_command_line_catalogue_check"))]
pub struct Args {
    #[arg(long = "check-catalog", help = trn("cli_check_catalog"))]
    pub check_catalog: bool,
    #[arg(long, help = trn("cli_catalog"))]
    pub catalog: Option<String>,
    #[arg(long, help = trn("cli_json"))]
    pub json: Option<String>,
    #[arg(long, help = trn("cli_list"))]
    pub list: bool,
    #[arg(long, help = trn("cli_update"))]
    pub update: bool,
    #[arg(long, value_name = "ID,ID", help = trn("cli_download"))]
    pub download: Option<String>,
    #[arg(long, help = trn("cli_verify"))]
    pub verify: bool,
    #[arg(long, help = trn("cli_health"))]
    pub health: bool,
    #[arg(long, help = trn("cli_full"))]
    pub full: bool,
    #[arg(long, value_name = "E:", help = trn("cli_drive"))]
    pub drive: Option<String>,
}

impl Args {
    pub fn uses_engine(&self) -> bool {
        self.list || self.update || self.download.is_some() || self.verify || self.health
    }
}

struct Session {
    engine: Engine,
    rx: mpsc::Receiver<Event>,
    tools: Vec<Tool>,
    iso_dir: String,
    cfg: crate::settings::Settings,
    drive: Option<Drive>,
}

impl Session {
    fn drain(&self, mut f: impl FnMut(Event)) {
        while let Ok(e) = self.rx.recv() {
            if matches!(e, Event::Busy(false)) {
                break;
            }
            f(e);
        }
    }

    fn usb(&self) -> Option<Arc<UsbState>> {
        let d = self.drive.as_ref()?;
        let u = self.engine.usb(&d.mountpoint, &self.iso_dir);
        u.reload();
        u.refresh();
        Some(u)
    }

    fn check(&self, tools: Vec<Tool>) -> HashMap<String, Result<Release, String>> {
        let mut out = HashMap::new();
        self.engine.check(tools);
        self.drain(|e| {
            if let Event::Checked(id, r) = e {
                out.insert(id, r);
            }
        });
        out
    }

    fn follow(&self) -> bool {
        let mut ok = true;
        let mut last: HashMap<String, u64> = HashMap::new();
        let names: HashMap<String, String> = self.tools.iter().map(|t| (t.id.clone(), t.name.clone())).collect();
        let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
        self.drain(|e| match e {
            Event::Log(m) => println!("{}", m),
            Event::Progress { id, done, total, phase, .. } => {
                if total > 0 {
                    let pct = done * 100 / total / 10 * 10;
                    if last.insert(id.clone(), pct) != Some(pct) {
                        println!("[{}] {} {}%", name(&id), trn(&phase), pct);
                    }
                }
            }
            Event::Finished(id, good, msg) => {
                ok &= good;
                println!("[{}] {}", name(&id), if good { trn("done").to_string() } else { format!("{}: {}", trn("failed"), msg) });
            }
            Event::Verified(id, res, hash) => {
                let label = match res.as_str() {
                    "ok" => trn("intact_2"),
                    "bad" => {
                        ok = false;
                        trn("corrupted")
                    }
                    "noref" => trn("reference_created_2"),
                    _ => trn("interrupted_2"),
                };
                println!("[{}] {} {}", name(&id), label, hash);
            }
            Event::Task { text, done, total, .. } => {
                if total > 0 {
                    let pct = done * 100 / total / 10 * 10;
                    if last.insert("task".into(), pct) != Some(pct) {
                        println!("{} {}%", text, pct);
                    }
                }
            }
            Event::TaskDone { text, error, .. } => {
                ok &= !error;
                println!("{}", text);
            }
            _ => {}
        });
        ok
    }
}

fn pick_drive(arg: Option<&str>) -> Result<Drive, String> {
    let drives = list_drives();
    let norm = |s: &str| s.trim().trim_end_matches(['\\', '/']).to_lowercase();
    let found = match arg {
        Some(a) => drives.iter().find(|d| norm(&d.mountpoint) == norm(a)).cloned(),
        None => {
            let v: Vec<&Drive> = drives.iter().filter(|d| d.has_ventoy()).collect();
            if v.len() == 1 { Some(v[0].clone()) } else { None }
        }
    };
    found.ok_or_else(|| {
        let l: Vec<String> = drives.iter().map(|d| d.display()).collect();
        crate::tr!("cli_choose_a_drive", l.join(", "))
    })
}

pub fn run_engine(a: &Args) -> i32 {
    let (iso_dir, tools) = match load_catalog(a.catalog.as_deref()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{}", crate::tr!("unreadable_catalogue", e));
            return 2;
        }
    };
    let cfg = crate::settings::load();
    let need_drive = a.update || a.download.is_some() || a.verify || a.health;
    let drive = match pick_drive(a.drive.as_deref()) {
        Ok(d) => Some(d),
        Err(m) if need_drive => {
            eprintln!("{}", m);
            return 2;
        }
        Err(_) => None,
    };
    let (engine, rx) = Engine::new(cfg.parallel, eframe::egui::Context::default());
    let s = Session { engine, rx, tools, iso_dir, cfg, drive };
    let mut ok = true;
    if a.list {
        ok &= list(&s, a);
    }
    if a.update {
        ok &= update(&s);
    }
    if let Some(ids) = &a.download {
        ok &= download(&s, ids);
    }
    if a.verify {
        ok &= verify(&s);
    }
    if a.health {
        ok &= health(&s, a.full);
    }
    if ok { 0 } else { 1 }
}

fn list(s: &Session, a: &Args) -> bool {
    let rel = s.check(s.tools.clone());
    let usb = s.usb();
    let mut rows = Vec::new();
    for t in &s.tools {
        let r = rel.get(&t.id).and_then(|r| r.as_ref().ok());
        let loc = usb.as_ref().and_then(|u| u.local_info(t));
        let st = match (rel.get(&t.id), r) {
            (Some(Err(_)), _) => trn("error").to_string(),
            _ => trn(status(loc.as_ref(), r)).to_string(),
        };
        rows.push((t.id.clone(), t.name.clone(), r.map(|r| r.version.clone()).unwrap_or_default(), loc.map(|l| l.version).unwrap_or_default(), st));
    }
    if let Some(f) = &a.json {
        let j: Vec<serde_json::Value> = rows.iter().map(|r| serde_json::json!({"id": r.0, "name": r.1, "online": r.2, "drive": r.3, "status": r.4})).collect();
        let _ = std::fs::write(f, serde_json::to_string_pretty(&j).unwrap_or_default());
    }
    println!("{}\t{}\t{}\t{}\t{}", "id", trn("tool"), trn("online"), trn("on_drive"), trn("status"));
    for r in &rows {
        println!("{}\t{}\t{}\t{}\t{}", r.0, r.1, r.2, r.3, r.4);
    }
    true
}

fn update(s: &Session) -> bool {
    let Some(usb) = s.usb() else { return false };
    let present: Vec<Tool> = s.tools.iter().filter(|t| usb.local_info(t).is_some()).cloned().collect();
    let rel = s.check(present.clone());
    let items: Vec<(Tool, Release)> = present
        .into_iter()
        .filter_map(|t| {
            let r = rel.get(&t.id)?.as_ref().ok()?.clone();
            (!r.manual && status(usb.local_info(&t).as_ref(), Some(&r)) == "Mise à jour").then_some((t, r))
        })
        .collect();
    if items.is_empty() {
        println!("{}", trn("your_catalogue_is_already_up"));
        return true;
    }
    start(s, items)
}

fn start(s: &Session, items: Vec<(Tool, Release)>) -> bool {
    let Some(d) = &s.drive else { return false };
    println!("{}", crate::tr!("download_s_scheduled_in_parallel", items.len(), s.cfg.parallel));
    s.engine.update(items, d.mountpoint.clone(), s.iso_dir.clone(), s.cfg.tofu, s.cfg.gpg_required);
    s.follow()
}

fn download(s: &Session, ids: &str) -> bool {
    let wanted: Vec<&str> = ids.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
    let mut ok = true;
    let mut tools = Vec::new();
    for id in &wanted {
        match s.tools.iter().find(|t| t.id == *id) {
            Some(t) => tools.push(t.clone()),
            None => {
                eprintln!("{}", crate::tr!("cli_unknown_tool", id));
                ok = false;
            }
        }
    }
    let rel = s.check(tools.clone());
    let mut items = Vec::new();
    for t in tools {
        match rel.get(&t.id) {
            Some(Ok(r)) if !r.manual => items.push((t, r.clone())),
            Some(Ok(_)) => {
                eprintln!("{}", crate::tr!("cli_manual_download", t.name));
                ok = false;
            }
            Some(Err(e)) => {
                eprintln!("[{}] {}", t.name, e);
                ok = false;
            }
            None => ok = false,
        }
    }
    if items.is_empty() {
        return false;
    }
    start(s, items) && ok
}

fn verify(s: &Session) -> bool {
    let Some(usb) = s.usb() else { return false };
    let items: Vec<(Tool, Option<String>)> = s.tools.iter().filter(|t| usb.local_info(t).is_some()).map(|t| (t.clone(), None)).collect();
    if items.is_empty() {
        println!("{}", trn("no_catalogue_iso_on_the"));
        return true;
    }
    let Some(d) = &s.drive else { return false };
    s.engine.verify_usb(items, d.mountpoint.clone(), s.iso_dir.clone());
    s.follow()
}

fn health(s: &Session, full: bool) -> bool {
    let Some(d) = &s.drive else { return false };
    let free = fs_free(Path::new(&d.mountpoint)).min(d.total).saturating_sub(64 << 20);
    let bytes = if full { free } else { free.min(1 << 30) };
    if bytes < 1 << 20 {
        eprintln!("{}", trn("not_enough_space"));
        return false;
    }
    s.engine.health(d.mountpoint.clone(), bytes);
    s.follow()
}

pub fn run_check(a: &Args) -> i32 {
    let (_, tools) = match load_catalog(a.catalog.as_deref()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{}", crate::tr!("unreadable_catalogue", e));
            return 2;
        }
    };
    let rt = tokio::runtime::Runtime::new().expect("runtime tokio");
    let http = Http::new();
    let res = rt.block_on(check_all(&http, &tools));
    let mut lines = vec!["| Outil | État | Version | Intégrité | GPG | Détail |".to_string(), "|---|---|---|---|---|---|".to_string()];
    for r in &res {
        lines.push(format!("| {} | {} | {} | {} | {} | {} |", r.name, if r.ok { "OK" } else { "ECHEC" }, r.version, r.integrity, r.gpg, r.detail));
    }
    let text = lines.join("\n");
    let out = a.json.clone().map(std::path::PathBuf::from).unwrap_or_else(|| app_dir().join("linkcheck.json"));
    if let Ok(j) = serde_json::to_string_pretty(&res) {
        let _ = std::fs::write(&out, j);
    }
    println!("{}", text);
    if let Ok(p) = std::env::var("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
            let _ = writeln!(f, "{}", text);
        }
    }
    let failed: Vec<&str> = res.iter().filter(|r| !r.ok).map(|r| r.name.as_str()).collect();
    if !failed.is_empty() {
        println!("\nECHECS : {}", failed.join(", "));
    }
    if failed.is_empty() { 0 } else { 1 }
}
