use fancy_regex::Regex;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Rx {
    re: Regex,
    names: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub whole: String,
    groups: HashMap<String, String>,
}

impl Caps {
    pub fn name(&self, n: &str) -> Option<&str> {
        self.groups.get(n).map(|s| s.as_str())
    }
}

impl Rx {
    pub fn new(pat: &str) -> Result<Rx, String> {
        let re = Regex::new(pat).map_err(|e| e.to_string())?;
        let names = re.capture_names().flatten().map(String::from).collect();
        Ok(Rx { re, names })
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.re.is_match(text).unwrap_or(false)
    }

    fn caps_of(&self, c: &fancy_regex::Captures) -> Caps {
        let mut groups = HashMap::new();
        for n in &self.names {
            if let Some(m) = c.name(n) {
                groups.insert(n.clone(), m.as_str().to_string());
            }
        }
        Caps { whole: c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default(), groups }
    }

    pub fn search(&self, text: &str) -> Option<Caps> {
        match self.re.captures(text) {
            Ok(Some(c)) => Some(self.caps_of(&c)),
            _ => None,
        }
    }

    pub fn find_all(&self, text: &str) -> Vec<Caps> {
        self.re.captures_iter(text).filter_map(|c| c.ok()).map(|c| self.caps_of(&c)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backreference_named() {
        let r = Rx::new(r"x/(?P<v>\d+)/f-(?P=v)\.iso").unwrap();
        let t = "a x/12/f-12.iso b x/3/f-4.iso";
        let all = r.find_all(t);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name("v"), Some("12"));
    }
    #[test]
    fn inline_flag() {
        assert!(Rx::new("(?i)abc$").unwrap().is_match("xxABC"));
        assert!(Rx::new("(").is_err());
    }
}
