pub fn fmt(n: f64) -> String {
    let mut n = if n.is_finite() { n } else { 0.0 };
    let units = if crate::i18n::is_en() { ["B", "KB", "MB", "GB", "TB"] } else { ["o", "Ko", "Mo", "Go", "To"] };
    for u in units {
        if n < 1024.0 {
            return format!("{:.1} {}", n, u);
        }
        n /= 1024.0;
    }
    format!("{:.1} {}", n, if crate::i18n::is_en() { "PB" } else { "Po" })
}

pub fn fmt_u(n: u64) -> String {
    fmt(n as f64)
}

pub fn fmt_opt(n: Option<u64>) -> String {
    n.map(fmt_u).unwrap_or_else(|| "?".into())
}

pub fn url_file_name(u: &str) -> String {
    let path = match url::Url::parse(u) {
        Ok(p) => p.path().to_string(),
        Err(_) => u.split(['?', '#']).next().unwrap_or("").to_string(),
    };
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        assert_eq!(fmt(0.0), "0.0 o");
        assert_eq!(fmt(1536.0), "1.5 Ko");
        assert_eq!(fmt(5.0 * 1024.0 * 1024.0 * 1024.0), "5.0 Go");
    }
    #[test]
    fn file_name() {
        assert_eq!(url_file_name("https://a.b/c/d.iso?x=1"), "d.iso");
        assert_eq!(url_file_name("https://a.b/c/d.iso/download"), "download");
    }
}
