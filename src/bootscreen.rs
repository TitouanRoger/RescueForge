use crate::catalog::Tool;
use crate::sync::UsbState;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MODES: &[&str] = &["1920x1080", "1280x720", "1024x768", "max"];

pub struct Options {
    pub image: Option<PathBuf>,
    pub gfxmode: String,
    pub icons: bool,
    pub dim: bool,
}

fn theme_dir(root: &Path) -> PathBuf {
    root.join("ventoy").join("theme")
}

pub fn theme_txt(background: bool, icon_size: u32) -> String {
    let desktop = if background { "desktop-image: \"background.png\"" } else { "desktop-color: \"#101820\"" };
    format!(
        "{desktop}\ntitle-text: \"\"\nterminal-font: \"Unifont Regular 16\"\nterminal-left: \"0\"\nterminal-top: \"0\"\nterminal-width: \"100%\"\nterminal-height: \"100%\"\nterminal-border: \"0\"\n\n+ boot_menu {{\n  left = 30%\n  top = 30%\n  width = 40%\n  height = 48%\n  item_font = \"Unifont Regular 16\"\n  item_color = \"#cccccc\"\n  selected_item_color = \"#ffffff\"\n  icon_width = {icon_size}\n  icon_height = {icon_size}\n  item_icon_space = 20\n  item_height = {}\n  item_padding = 0\n  item_spacing = 6\n  scrollbar = true\n  scrollbar_width = 20\n}}\n\n+ hbox {{\n  top = 82%\n  left = 30%\n  width = 40%\n  height = 25\n  + label {{ text = \"@VTOY_HOTKEY_TIP@\" color = \"#cccccc\" align = \"left\" }}\n}}\n",
        icon_size + 8
    )
}

fn size_of(mode: &str) -> (u32, u32) {
    let mut p = mode.split('x').filter_map(|n| n.parse::<u32>().ok());
    match (p.next(), p.next()) {
        (Some(w), Some(h)) => (w, h),
        _ => (1920, 1080),
    }
}

fn background(src: &Path, mode: &str, dim: bool, dest: &Path) -> Result<(), String> {
    let img = image::open(src).map_err(|e| e.to_string())?;
    let (w, h) = size_of(mode);
    let mut out = img.resize_to_fill(w, h, image::imageops::FilterType::Lanczos3);
    if dim {
        out = out.brighten(-70);
    }
    out.save_with_format(dest, image::ImageFormat::Png).map_err(|e| e.to_string())
}

pub fn apply(usb: &UsbState, tools: &[Tool], o: &Options) -> Result<usize, String> {
    let dir = theme_dir(&usb.root);
    let icons_dir = dir.join("icons");
    std::fs::create_dir_all(&icons_dir).map_err(|e| e.to_string())?;
    let has_bg = match &o.image {
        Some(p) => {
            background(p, &o.gfxmode, o.dim, &dir.join("background.png"))?;
            true
        }
        None => {
            let _ = std::fs::remove_file(dir.join("background.png"));
            false
        }
    };
    std::fs::write(dir.join("theme.txt"), theme_txt(has_bg, 48)).map_err(|e| e.to_string())?;

    usb.reload();
    usb.refresh();
    let mut classes: Vec<Value> = Vec::new();
    let mut ours: Vec<&str> = Vec::new();
    for t in tools {
        ours.push(&t.id);
        let _ = std::fs::remove_file(icons_dir.join(format!("{}.png", t.id)));
        if !o.icons {
            continue;
        }
        let Some(path) = usb.local_info(t).and_then(|r| usb.path_of(&r)) else { continue };
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
        if std::fs::copy(crate::icons::path(&t.id), icons_dir.join(format!("{}.png", t.id))).is_ok() {
            classes.push(json!({"key": name, "class": t.id}));
        }
    }

    let (f, mut data) = crate::ventoyjson::load(&usb.root).map_err(|e| e.to_string())?;
    data.insert("theme".into(), json!({"file": "/ventoy/theme/theme.txt", "gfxmode": o.gfxmode, "display_mode": "GUI"}));
    let mut list = match data.remove("menu_class") {
        Some(Value::Array(a)) => a,
        _ => vec![],
    };
    list.retain(|e| !e.get("class").and_then(|c| c.as_str()).map(|c| ours.contains(&c)).unwrap_or(false));
    let n = classes.len();
    list.extend(classes);
    if list.is_empty() {
        data.remove("menu_class");
    } else {
        data.insert("menu_class".into(), Value::Array(list));
    }
    crate::ventoyjson::save(&f, data).map_err(|e| e.to_string())?;
    Ok(n)
}

pub fn reset(usb: &UsbState, tools: &[Tool]) -> Result<(), String> {
    let (f, mut data) = crate::ventoyjson::load(&usb.root).map_err(|e| e.to_string())?;
    data.remove("theme");
    if let Some(Value::Array(a)) = data.get_mut("menu_class") {
        a.retain(|e| !e.get("class").and_then(|c| c.as_str()).map(|c| tools.iter().any(|t| t.id == c)).unwrap_or(false));
    }
    if matches!(data.get("menu_class"), Some(Value::Array(a)) if a.is_empty()) {
        data.remove("menu_class");
    }
    crate::ventoyjson::save(&f, data).map_err(|e| e.to_string())?;
    let dir = theme_dir(&usb.root);
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn installed(root: &Path) -> bool {
    theme_dir(root).join("theme.txt").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_uses_image_or_colour() {
        assert!(theme_txt(true, 48).starts_with("desktop-image: \"background.png\""));
        assert!(theme_txt(false, 48).starts_with("desktop-color:"));
        assert!(theme_txt(true, 48).contains("icon_width = 48"));
    }

    #[test]
    fn parses_modes() {
        assert_eq!(size_of("1280x720"), (1280, 720));
        assert_eq!(size_of("max"), (1920, 1080));
    }

    #[test]
    fn apply_then_reset_keeps_user_settings() {
        let d = std::env::temp_dir().join(format!("rf-boot-{}", std::process::id()));
        std::fs::create_dir_all(d.join("ventoy")).unwrap();
        std::fs::write(d.join("ventoy").join("ventoy.json"), r#"{"control":[{"VTOY_DEFAULT_MENU_MODE":"1"}],"menu_class":[{"key":"mine","class":"custom"}]}"#).unwrap();
        let usb = UsbState::new(d.to_str().unwrap(), "ISO");
        let img = image::RgbImage::from_pixel(64, 64, image::Rgb([200, 30, 30]));
        let src = d.join("pic.png");
        img.save(&src).unwrap();
        let o = Options { image: Some(src), gfxmode: "1280x720".into(), icons: true, dim: true };
        apply(&usb, &[], &o).unwrap();
        let bg = image::open(d.join("ventoy/theme/background.png")).unwrap();
        assert_eq!((bg.width(), bg.height()), (1280, 720));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join("ventoy/ventoy.json")).unwrap()).unwrap();
        assert_eq!(v["theme"]["file"], "/ventoy/theme/theme.txt");
        assert!(installed(&d));
        reset(&usb, &[]).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join("ventoy/ventoy.json")).unwrap()).unwrap();
        assert!(v.get("theme").is_none());
        assert!(v.get("control").is_some());
        assert_eq!(v["menu_class"][0]["class"], "custom");
        assert!(!installed(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
