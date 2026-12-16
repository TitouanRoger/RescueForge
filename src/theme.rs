use std::sync::atomic::{AtomicBool, Ordering};
use eframe::egui::{self, vec2, Color32, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, TextStyle, Ui};

static LIGHT: AtomicBool = AtomicBool::new(false);

macro_rules! palette {
    ($($name:ident: $dark:expr, $light:expr;)*) => {
        $(
            #[allow(non_snake_case)]
            pub fn $name() -> Color32 {
                if LIGHT.load(Ordering::Relaxed) { $light } else { $dark }
            }
        )*
    };
}

palette! {
    BG: Color32::from_rgb(0x0B, 0x10, 0x18), Color32::from_rgb(0xF4, 0xF1, 0xEC);
    PANEL: Color32::from_rgb(0x10, 0x18, 0x27), Color32::from_rgb(0xFF, 0xFF, 0xFF);
    BTN: Color32::from_rgb(0x16, 0x1F, 0x30), Color32::from_rgb(0xEA, 0xE5, 0xDD);
    BORDER: Color32::from_rgb(0x26, 0x34, 0x4F), Color32::from_rgb(0xC9, 0xC1, 0xB6);
    ACCENT: Color32::from_rgb(0xFF, 0x8A, 0x1F), Color32::from_rgb(0xD9, 0x62, 0x00);
    GOLD: Color32::from_rgb(0xFF, 0xC2, 0x1A), Color32::from_rgb(0x9A, 0x62, 0x00);
    TEXT: Color32::from_rgb(0xF2, 0xE9, 0xDF), Color32::from_rgb(0x1F, 0x24, 0x30);
    MUTED: Color32::from_rgb(0x8A, 0x93, 0xA6), Color32::from_rgb(0x5A, 0x62, 0x74);
    OK: Color32::from_rgb(0x3D, 0xDC, 0x97), Color32::from_rgb(0x0F, 0x7A, 0x56);
    BAD: Color32::from_rgb(0xFF, 0x6B, 0x6B), Color32::from_rgb(0xC0, 0x2F, 0x2F);
    VIOLET: Color32::from_rgb(0xB3, 0x9D, 0xDB), Color32::from_rgb(0x6A, 0x4C, 0xB0);
    LOGCOL: Color32::from_rgb(0xFF, 0xD9, 0xA8), Color32::from_rgb(0x7A, 0x4A, 0x10);
    DISABLED: Color32::from_rgb(0x4E, 0x5A, 0x72), Color32::from_rgb(0xA6, 0xAD, 0xBA);
}

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

pub fn status_color(st: &str) -> Color32 {
    match st {
        "Analyse…" | "Absent" => MUTED(),
        "À jour" => OK(),
        "Mise à jour" => GOLD(),
        "Manuel" => VIOLET(),
        "Erreur" => BAD(),
        _ => TEXT(),
    }
}

pub fn setup(ctx: &egui::Context, light: bool) {
    let mut fonts = FontDefinitions::default();
    for (name, path, front) in [("segoeui", r"C:\Windows\Fonts\segoeui.ttf", true), ("seguisym", r"C:\Windows\Fonts\seguisym.ttf", false)] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.into(), FontData::from_owned(bytes));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                let v = fonts.families.entry(fam.clone()).or_default();
                if front && fam == FontFamily::Proportional {
                    v.insert(0, name.into());
                } else {
                    v.push(name.into());
                }
            }
        }
    }
    ctx.set_fonts(fonts);
    apply(ctx, light);
}

fn pick(dark: Color32, light: Color32) -> Color32 {
    if is_light() { light } else { dark }
}

pub fn apply(ctx: &egui::Context, light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = BG();
    v.window_fill = BG();
    v.extreme_bg_color = PANEL();
    v.faint_bg_color = pick(Color32::from_rgb(0x0E, 0x15, 0x21), Color32::from_rgb(0xEF, 0xEB, 0xE5));
    v.override_text_color = Some(TEXT());
    v.window_stroke = Stroke::new(1.0_f32, BORDER());
    v.selection.bg_fill = pick(Color32::from_rgb(0x7A, 0x3A, 0x0A), Color32::from_rgb(0xF6, 0xD3, 0xB0));
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT());
    v.hyperlink_color = ACCENT();
    let r: f32 = 8.0;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.rounding = r.into();
    }
    v.widgets.noninteractive.rounding = r.into();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pick(Color32::from_rgb(0x18, 0x22, 0x38), Color32::from_rgb(0xDD, 0xD6, 0xCB)));
    v.widgets.inactive.weak_bg_fill = BTN();
    v.widgets.inactive.bg_fill = BTN();
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER());
    v.widgets.hovered.weak_bg_fill = BTN();
    v.widgets.hovered.bg_fill = BTN();
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT());
    v.widgets.active.weak_bg_fill = pick(Color32::from_rgb(0x2A, 0x1A, 0x0C), Color32::from_rgb(0xF6, 0xD3, 0xB0));
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT());
    ctx.set_visuals(v);

    let mut s = (*ctx.style()).clone();
    s.spacing.button_padding = vec2(14.0, 7.0);
    s.spacing.item_spacing = vec2(8.0, 8.0);
    s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    s.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    s.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
    ctx.set_style(s);
}

pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), Color32::BLACK);
    let size = galley.size() + vec2(32.0, 14.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let fill = if !enabled {
        pick(Color32::from_rgb(0x1E, 0x29, 0x40), Color32::from_rgb(0xDD, 0xD6, 0xCB))
    } else if resp.hovered() {
        GOLD()
    } else {
        ACCENT()
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    let col = if enabled { Color32::from_rgb(0x1A, 0x0E, 0x02) } else { DISABLED() };
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), col);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, col);
    resp
}

pub fn button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(enabled, egui::Button::new(text))
}

pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xB0, 0x2A, 0x2A)))
}

pub fn bar(ui: &mut Ui, frac: f32, text: &str, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.painter().rect_filled(rect, 6.0, BTN());
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let w = (rect.width() * f).max(8.0);
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(w, rect.height())), 6.0, ACCENT());
    }
    if !text.is_empty() {
        let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(12.0), TEXT());
        let pos = rect.center() - g.size() / 2.0;
        ui.painter().galley(pos, g, TEXT());
    }
}

pub enum Icon {
    Play,
    Pause,
    Trash,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, enabled: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    let bg = if enabled && resp.hovered() { pick(Color32::from_rgb(0x1E, 0x2A, 0x42), Color32::from_rgb(0xDD, 0xD6, 0xCB)) } else { BTN() };
    ui.painter().rect(rect, 6.0_f32, bg, Stroke::new(1.0_f32, if enabled && resp.hovered() { ACCENT() } else { BORDER() }));
    let col = match (&icon, enabled) {
        (_, false) => DISABLED(),
        (Icon::Trash, _) => Color32::from_rgb(0xFF, 0x7A, 0x6B),
        _ => GOLD(),
    };
    let c = rect.center();
    let p = ui.painter();
    match icon {
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![Pos2::new(c.x - 4.0, c.y - 6.5), Pos2::new(c.x + 6.0, c.y), Pos2::new(c.x - 4.0, c.y + 6.5)], col, Stroke::NONE));
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x - 3.5, c.y), vec2(3.5, 12.0)), 1.0, col);
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x + 3.5, c.y), vec2(3.5, 12.0)), 1.0, col);
        }
        Icon::Trash => {
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x, c.y - 5.0), vec2(12.0, 2.0)), 1.0, col);
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x, c.y - 7.0), vec2(5.0, 2.5)), 1.0, col);
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x, c.y + 2.5), vec2(10.0, 11.0)), 2.0, col);
        }
    }
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text.into()).color(MUTED()));
}

pub fn warn_text(t: impl Into<String>) -> egui::RichText {
    egui::RichText::new(t.into()).color(GOLD())
}

pub fn cat_color(name: &str) -> Color32 {
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 360;
    egui::ecolor::Hsva::new(h as f32 / 360.0, 0.5, 0.62, 1.0).into()
}

pub fn avatar(ui: &mut egui::Ui, name: &str, category: &str, icon: Option<&egui::TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
    if let Some(tex) = icon {
        ui.painter().rect_filled(rect, 5.0_f32, Color32::from_gray(236));
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(tex.id(), rect.shrink(2.0), uv, Color32::WHITE);
        return;
    }
    ui.painter().rect_filled(rect, 5.0_f32, cat_color(category));
    let c = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, c, egui::FontId::proportional(12.0), Color32::WHITE);
}
