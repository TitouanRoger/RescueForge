use crate::catalog::{app_dir, load_catalog};
use crate::i18n::trn;
use crate::http::Http;
use crate::linkcheck::check_all;
use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "rescueforge", about = trn("rescueforge_command_line_catalogue_check"))]
pub struct Args {
    #[arg(long = "check-catalog")]
    pub check_catalog: bool,
    #[arg(long)]
    pub catalog: Option<String>,
    #[arg(long)]
    pub json: Option<String>,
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
