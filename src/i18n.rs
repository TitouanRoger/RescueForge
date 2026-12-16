use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const SOURCES: &[(&str, &str)] = &[
    ("fr", include_str!("../lang/fr.json")),
    ("en", include_str!("../lang/en.json")),
    ("es", include_str!("../lang/es.json")),
    ("de", include_str!("../lang/de.json")),
    ("it", include_str!("../lang/it.json")),
];

struct Lang {
    code: &'static str,
    name: String,
    texts: HashMap<String, String>,
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static LANGS: OnceLock<Vec<Lang>> = OnceLock::new();
static BY_SOURCE: OnceLock<HashMap<String, String>> = OnceLock::new();

fn langs() -> &'static [Lang] {
    LANGS.get_or_init(|| {
        SOURCES
            .iter()
            .map(|(code, raw)| {
                let mut texts: HashMap<String, String> = serde_json::from_str(raw).expect("lang file");
                let name = texts.remove("_name").unwrap_or_else(|| code.to_string());
                Lang { code, name, texts }
            })
            .collect()
    })
}

pub fn available() -> Vec<(&'static str, String)> {
    langs().iter().map(|l| (l.code, l.name.clone())).collect()
}

pub fn set(lang: &str) {
    let i = langs().iter().position(|l| l.code == lang).unwrap_or(0);
    CURRENT.store(i, Ordering::Relaxed);
}

pub fn is_fr() -> bool {
    langs()[CURRENT.load(Ordering::Relaxed)].code == "fr"
}

pub fn default_lang() -> String {
    #[cfg(windows)]
    let code = match unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
        0x0c => "fr",
        0x0a => "es",
        0x07 => "de",
        0x10 => "it",
        _ => "en",
    };
    #[cfg(not(windows))]
    let code = {
        let l = std::env::var("LANG").unwrap_or_default();
        ["fr", "es", "de", "it"].into_iter().find(|c| l.starts_with(c)).unwrap_or("en")
    };
    code.into()
}

pub fn trn(s: &str) -> &str {
    let langs = langs();
    let cur = &langs[CURRENT.load(Ordering::Relaxed)];
    if let Some(t) = cur.texts.get(s) {
        return t;
    }
    let by_source = BY_SOURCE.get_or_init(|| langs[0].texts.iter().map(|(k, v)| (v.clone(), k.clone())).collect());
    match by_source.get(s).and_then(|k| cur.texts.get(k).or_else(|| langs[0].texts.get(k))) {
        Some(t) => t,
        None => s,
    }
}

pub fn fmt(template: &'static str, args: &[String]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut rest = trn(template);
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        out.push_str(it.next().map(String::as_str).unwrap_or(""));
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

#[macro_export]
macro_rules! tr {
    ($f:literal) => {
        $crate::i18n::trn($f).to_string()
    };
    ($f:literal, $($a:expr),+ $(,)?) => {
        $crate::i18n::fmt($f, &[$($a.to_string()),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders() {
        assert_eq!(fmt("a {} b {}", &["1".into(), "2".into()]), "a 1 b 2");
    }

    #[test]
    fn every_language_matches_the_reference() {
        let all = langs();
        for l in &all[1..] {
            for (k, ref_text) in &all[0].texts {
                if let Some(t) = l.texts.get(k) {
                    assert_eq!(ref_text.matches("{}").count(), t.matches("{}").count(), "{} / {}", l.code, k);
                }
            }
        }
    }

    #[test]
    fn keys_used_in_code_exist() {
        assert!(langs()[0].texts.contains_key("error"));
    }
}
