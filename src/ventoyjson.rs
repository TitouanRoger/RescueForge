use crate::catalog::Tool;
use crate::sync::UsbState;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub fn generate(usb: &UsbState, tools: &[Tool]) -> std::io::Result<(usize, PathBuf)> {
    let (f, mut data) = load(&usb.root)?;
    usb.reload();
    usb.refresh();
    let mut alias: Vec<(String, Value)> = Vec::new();
    if let Some(Value::Array(a)) = data.get("menu_alias") {
        for e in a {
            if let Some(img) = e.get("image").and_then(|i| i.as_str()) {
                match alias.iter_mut().find(|(i, _)| i == img) {
                    Some(x) => x.1 = e.clone(),
                    None => alias.push((img.to_string(), e.clone())),
                }
            }
        }
    }
    let mut n = 0;
    for t in tools {
        let Some(loc) = usb.local_info(t) else { continue };
        let Some(p) = usb.path_of(&loc) else { continue };
        let img = format!("/{}", p.strip_prefix(&usb.root).unwrap_or(&p).to_string_lossy().replace('\\', "/"));
        let a = if loc.version == "?" || loc.version == "manuel" { t.name.clone() } else { format!("{} {}", t.name, loc.version) };
        let e = json!({"image": img, "alias": a});
        match alias.iter_mut().find(|(i, _)| *i == img) {
            Some(x) => x.1 = e,
            None => alias.push((img, e)),
        }
        n += 1;
    }
    alias.retain(|(i, _)| usb.root.join(i.trim_start_matches('/')).exists());
    data.insert("menu_alias".into(), Value::Array(alias.into_iter().map(|(_, v)| v).collect()));
    save(&f, data)?;
    Ok((n, f))
}

pub fn load(root: &Path) -> std::io::Result<(PathBuf, Map<String, Value>)> {
    let vt = root.join("ventoy");
    std::fs::create_dir_all(&vt)?;
    let f = vt.join("ventoy.json");
    let mut data: Map<String, Value> = Map::new();
    if f.exists() {
        let bak = vt.join("ventoy.json.bak");
        if !bak.exists() {
            let _ = std::fs::copy(&f, &bak);
        }
        if let Ok(t) = std::fs::read_to_string(&f) {
            if let Ok(Value::Object(m)) = serde_json::from_str(t.trim_start_matches('\u{feff}')) {
                data = m;
            }
        }
    }
    Ok((f, data))
}

pub fn save(f: &Path, data: Map<String, Value>) -> std::io::Result<()> {
    std::fs::write(f, serde_json::to_string_pretty(&Value::Object(data)).unwrap_or_default())
}
