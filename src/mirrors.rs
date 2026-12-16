use regex::Regex;
use std::sync::OnceLock;

const MIRRORS: [&str; 5] = ["freefr", "netcologne", "cfhcable", "versaweb", "phoenixnap"];

fn old_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^https://sourceforge\.net/projects/([^/]+)/files/(.+?)/download$").unwrap())
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

pub fn mirror_urls(url: &str) -> Vec<String> {
    let mut out: Vec<String>;
    let mut path: Option<String> = None;
    if let Some(m) = old_rx().captures(url) {
        let p = format!("/project/{}/{}", &m[1], &m[2]);
        out = vec![format!("https://downloads.sourceforge.net{}", p), url.to_string()];
        path = Some(p);
    } else {
        out = vec![url.to_string()];
        if let Ok(u) = url::Url::parse(url) {
            if u.host_str() == Some("downloads.sourceforge.net") {
                path = Some(u.path().to_string());
            }
        }
    }
    if let Some(p) = path {
        for m in MIRRORS {
            out.push(format!("https://{}.dl.sourceforge.net{}?viasf=1", m, p));
        }
    }
    dedup(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain() {
        assert_eq!(mirror_urls("https://example.org/a.iso"), vec!["https://example.org/a.iso"]);
    }
    #[test]
    fn sourceforge_old() {
        let v = mirror_urls("https://sourceforge.net/projects/clonezilla/files/x/y.iso/download");
        assert_eq!(v[0], "https://downloads.sourceforge.net/project/clonezilla/x/y.iso");
        assert_eq!(v.len(), 7);
        assert!(v[2].starts_with("https://freefr.dl.sourceforge.net/project/clonezilla/x/y.iso"));
    }
}
