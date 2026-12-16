use crate::gpgverify::{verify_detached, GpgErr};
use crate::http::{Http, RESOLVE_TIMEOUT};
use crate::mirrors::mirror_urls;
use crate::rx::Rx;
use crate::util::url_file_name;
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::time::Duration;

pub const HASH_BUDGET: u64 = 30;
pub const SIZE_BUDGET: u64 = 15;
pub const TOTAL_BUDGET: u64 = 75;

const KEYSERVERS: [&str; 2] = [
    "https://keyserver.ubuntu.com/pks/lookup?op=get&options=mr&search=0x{fp}",
    "https://keys.openpgp.org/vks/v1/by-fingerprint/{fp}",
];

const BUNDLED: &str = include_str!("../catalog.json");

const PORTABLE_MARKER: &str = "portable.txt";

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

pub fn portable_marker() -> bool {
    exe_dir().map(|d| d.join(PORTABLE_MARKER).exists()).unwrap_or(false)
}

pub fn set_portable(on: bool) -> std::io::Result<()> {
    let dir = exe_dir().ok_or_else(|| std::io::Error::other("exe"))?;
    let marker = dir.join(PORTABLE_MARKER);
    if on {
        let data = dir.join("data");
        std::fs::create_dir_all(&data)?;
        std::fs::write(&marker, b"")?;
        for f in ["settings.json", "catalog.user.json"] {
            let src = app_dir().join(f);
            if src.exists() && !data.join(f).exists() {
                let _ = std::fs::copy(&src, data.join(f));
            }
        }
    } else if marker.exists() {
        std::fs::remove_file(&marker)?;
    }
    Ok(())
}

pub fn app_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let p = match exe_dir().filter(|d| d.join(PORTABLE_MARKER).exists()) {
            Some(d) => d.join("data"),
            None => std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local").join("share"))
                .join("RescueForge"),
        };
        let _ = std::fs::create_dir_all(&p);
        p
    })
    .clone()
}

pub fn vkey(v: &str) -> Vec<u64> {
    let rx = Regex::new(r"\d+").unwrap();
    rx.find_iter(v).filter_map(|m| m.as_str().parse().ok()).collect()
}

pub fn max_by_vkey<'a, I: IntoIterator<Item = &'a String>>(it: I) -> Option<&'a String> {
    let mut best: Option<(&String, Vec<u64>)> = None;
    for s in it {
        let k = vkey(s);
        if best.as_ref().map(|(_, bk)| k > *bk).unwrap_or(true) {
            best = Some((s, k));
        }
    }
    best.map(|b| b.0)
}

pub fn norm_version(v: &str) -> String {
    let rx = Regex::new(r"^[A-Z][a-z]{2}, \d{1,2} [A-Z][a-z]{2} \d{4}").unwrap();
    if rx.is_match(v) {
        if let Ok(d) = chrono::DateTime::parse_from_rfc2822(v) {
            return d.format("%Y-%m-%d").to_string();
        }
    }
    v.to_string()
}

pub fn gh_headers() -> Option<String> {
    std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty()).map(|t| format!("Bearer {}", t))
}

fn gh_get(http: &Http, url: &str) -> reqwest::RequestBuilder {
    let rb = http.get(url).timeout(RESOLVE_TIMEOUT);
    match gh_headers() {
        Some(a) => rb.header(reqwest::header::AUTHORIZATION, a),
        None => rb,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub filename: String,
    pub iso_name: String,
    pub sha256: Option<String>,
    pub md5: Option<String>,
    pub base: String,
    pub archive: Option<String>,
    pub manual: bool,
    pub page_url: String,
    pub size: Option<u64>,
    pub gpg: Option<(String, String)>,
    pub alt: Vec<String>,
}

impl Release {
    pub fn new(version: &str, url: &str, filename: &str, iso_name: &str) -> Release {
        Release { version: version.into(), url: url.into(), filename: filename.into(), iso_name: iso_name.into(), ..Default::default() }
    }
    pub fn has_hash(&self) -> bool {
        self.sha256.is_some() || self.md5.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub category: String,
    pub source: Value,
    pub checksum: Value,
    pub archive: Option<String>,
    pub local_regex: Option<String>,
    pub local_regex_user: Option<String>,
    pub notes: String,
    pub desc: String,
    pub desc_en: String,
    local_rx: Option<Rx>,
}

fn s_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string())
}

impl Tool {
    pub fn from_json(d: &Value) -> Result<Tool> {
        let g = |k: &str| s_of(d, k).ok_or_else(|| anyhow!("{}", crate::tr!("missing_field", k)));
        let non_empty = |k: &str| s_of(d, k).filter(|s| !s.is_empty());
        let mut t = Tool {
            id: g("id")?,
            name: g("name")?,
            category: g("category")?,
            source: d.get("source").cloned().ok_or_else(|| anyhow!("{}", crate::tr!("missing_field_source")))?,
            checksum: d.get("checksum").cloned().unwrap_or_else(|| json!({"type": "none"})),
            archive: non_empty("archive"),
            local_regex: non_empty("local_regex"),
            local_regex_user: None,
            notes: s_of(d, "notes").unwrap_or_default(),
            desc: s_of(d, "desc").unwrap_or_default(),
            desc_en: s_of(d, "desc_en").unwrap_or_default(),
            local_rx: None,
        };
        t.local_regex_user = t.local_regex.clone();
        if t.local_regex.is_none() {
            let typ = t.src("type").unwrap_or_default();
            if typ == "scrape" && t.archive.is_none() && t.source.get("filename_template").is_none() {
                t.local_regex = t.src("link_regex");
            } else if typ == "latest" || typ == "static" {
                if let Some(u) = t.src("url") {
                    t.local_regex = Some(format!("{}$", regex::escape(&url_file_name(&u))));
                }
            }
        }
        t.local_rx = t.local_regex.as_deref().and_then(|r| Rx::new(r).ok());
        Ok(t)
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), self.id.clone().into());
        m.insert("name".into(), self.name.clone().into());
        m.insert("category".into(), self.category.clone().into());
        m.insert("source".into(), self.source.clone());
        m.insert("checksum".into(), self.checksum.clone());
        if let Some(a) = &self.archive {
            m.insert("archive".into(), a.clone().into());
        }
        if let Some(l) = &self.local_regex_user {
            m.insert("local_regex".into(), l.clone().into());
        }
        if !self.notes.is_empty() {
            m.insert("notes".into(), self.notes.clone().into());
        }
        if !self.desc.is_empty() {
            m.insert("desc".into(), self.desc.clone().into());
        }
        if !self.desc_en.is_empty() {
            m.insert("desc_en".into(), self.desc_en.clone().into());
        }
        Value::Object(m)
    }

    pub fn description(&self) -> &str {
        if !crate::i18n::is_fr() && !self.desc_en.is_empty() {
            &self.desc_en
        } else {
            &self.desc
        }
    }

    pub fn src(&self, k: &str) -> Option<String> {
        s_of(&self.source, k)
    }
    pub fn src_type(&self) -> String {
        self.src("type").unwrap_or_default()
    }
    pub fn local_rx(&self) -> Option<&Rx> {
        self.local_rx.as_ref()
    }
    pub fn open_url(&self) -> Option<String> {
        self.src("open_url").or_else(|| {
            if matches!(self.src_type().as_str(), "manual" | "fido") {
                self.src("page_url")
            } else {
                None
            }
        })
    }
}

pub fn bundled_catalog() -> Value {
    serde_json::from_str(BUNDLED).expect("catalog.json embarqué invalide")
}

fn read_json(p: &std::path::Path) -> Result<Value> {
    let t = std::fs::read_to_string(p)?;
    Ok(serde_json::from_str(t.trim_start_matches('\u{feff}'))?)
}

fn tools_of(v: &Value) -> Result<Vec<Tool>> {
    v.get("tools").and_then(|t| t.as_array()).ok_or_else(|| anyhow!("{}", crate::tr!("catalogue_without_a_tools_list")))?.iter().map(Tool::from_json).collect()
}

pub async fn fetch_remote(http: &Http, url: &str) -> Result<Vec<Tool>> {
    let r = http.get(url).timeout(RESOLVE_TIMEOUT).send().await?;
    if !r.status().is_success() {
        return Err(anyhow!("{}", crate::tr!("http_on", r.status().as_u16(), url)));
    }
    let b = r.bytes().await?;
    if b.len() > 2_000_000 {
        return Err(anyhow!("{}", crate::tr!("catalogue_too_large")));
    }
    let v: Value = serde_json::from_slice(&b).map_err(|e| anyhow!("{}", crate::tr!("invalid_catalogue", e)))?;
    tools_of(&v)
}

pub fn load_catalog(path: Option<&str>) -> Result<(String, Vec<Tool>)> {
    let base = bundled_catalog();
    let iso_dir = s_of(&base, "iso_dir").unwrap_or_else(|| "ISO".into());
    let mut tools = tools_of(&base)?;
    if let Some(p) = path {
        let full = read_json(std::path::Path::new(p))?;
        return Ok((s_of(&full, "iso_dir").unwrap_or(iso_dir), tools_of(&full)?));
    }
    let (user, legacy) = (app_dir().join("catalog.user.json"), app_dir().join("catalog.json"));
    if user.exists() {
        let u = read_json(&user)?;
        let remove: Vec<String> = u.get("remove").and_then(|r| r.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        tools.retain(|t| !remove.contains(&t.id));
        for d in u.get("add_or_replace").and_then(|a| a.as_array()).cloned().unwrap_or_default() {
            let t = Tool::from_json(&d)?;
            match tools.iter().position(|x| x.id == t.id) {
                Some(i) => tools[i] = t,
                None => tools.push(t),
            }
        }
    } else if legacy.exists() {
        if let Ok(v) = read_json(&legacy) {
            if let Ok(t) = tools_of(&v) {
                tools = t;
            }
        }
    }
    Ok((iso_dir, tools))
}

pub fn save_user_catalog(tools: &[Tool]) -> Result<()> {
    let base: Vec<Tool> = tools_of(&bundled_catalog())?;
    let base_map: Vec<(String, Value)> = base.iter().map(|t| (t.id.clone(), t.to_json())).collect();
    let cur: Vec<(String, Value)> = tools.iter().map(|t| (t.id.clone(), t.to_json())).collect();
    let remove: Vec<&String> = base_map.iter().map(|(i, _)| i).filter(|i| !cur.iter().any(|(c, _)| c == *i)).collect();
    let add: Vec<&Value> = cur.iter().filter(|(i, d)| base_map.iter().find(|(b, _)| b == i).map(|(_, bd)| bd != d).unwrap_or(true)).map(|(_, d)| d).collect();
    let user = json!({"schema": 2, "remove": remove, "add_or_replace": add});
    std::fs::write(app_dir().join("catalog.user.json"), serde_json::to_string_pretty(&user)?)?;
    Ok(())
}

pub fn reset_user_catalog() {
    for n in ["catalog.user.json", "catalog.json"] {
        let _ = std::fs::remove_file(app_dir().join(n));
    }
}

pub fn size_of(h: &reqwest::header::HeaderMap) -> Option<u64> {
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    if let Some(cr) = get("content-range") {
        let tail = cr.rsplit('/').next().unwrap_or("");
        if let Ok(n) = tail.parse::<u64>() {
            return Some(n);
        }
    }
    get("content-length").and_then(|c| c.parse().ok())
}

fn is_html(h: &reqwest::header::HeaderMap) -> bool {
    h.get("content-type").and_then(|v| v.to_str().ok()).map(|s| s.contains("text/html")).unwrap_or(false)
}

fn cands(urls: &[String], alt: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for u in urls.iter().chain(alt.iter()) {
        for m in mirror_urls(u) {
            if !out.contains(&m) {
                out.push(m);
            }
        }
    }
    out
}

pub struct Body {
    pub content: Vec<u8>,
}
impl Body {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.content).into_owned()
    }
    pub fn json(&self) -> Result<Value> {
        Ok(serde_json::from_slice(&self.content)?)
    }
}

pub async fn get_any(http: &Http, urls: &[String]) -> Result<Body> {
    let mut last = anyhow!("{}", crate::tr!("link_unreachable"));
    for u in cands(urls, &[]).into_iter().take(4) {
        match http.get(&u).timeout(RESOLVE_TIMEOUT).send().await {
            Ok(r) => {
                let st = r.status();
                if st.as_u16() < 400 && !is_html(r.headers()) {
                    match r.bytes().await {
                        Ok(b) => return Ok(Body { content: b.to_vec() }),
                        Err(e) => last = e.into(),
                    }
                } else if st.as_u16() >= 400 {
                    last = anyhow!("{}", crate::tr!("http_on", st.as_u16(), u));
                } else {
                    last = anyhow!("{}", crate::tr!("html_page_received_instead_of", u));
                }
            }
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

pub async fn probe(http: &Http, url: &str, alt: &[String]) -> Result<(reqwest::header::HeaderMap, Option<u64>)> {
    let mut last = anyhow!("{}", crate::tr!("link_unreachable"));
    for u in cands(&[url.to_string()], alt).into_iter().take(4) {
        if let Ok(r) = http.head(&u).timeout(RESOLVE_TIMEOUT).send().await {
            if r.status().as_u16() < 400 && !is_html(r.headers()) {
                if let Some(s) = size_of(r.headers()) {
                    return Ok((r.headers().clone(), Some(s)));
                }
            }
        }
        match http.get(&u).header("Range", "bytes=0-0").timeout(RESOLVE_TIMEOUT).send().await {
            Ok(r) => {
                if r.status().as_u16() < 400 && !is_html(r.headers()) {
                    return Ok((r.headers().clone(), size_of(r.headers())));
                }
                last = anyhow!("{}", crate::tr!("http_on", r.status().as_u16(), u));
            }
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

fn fmt_tpl(tpl: &str, rel: &Release) -> String {
    tpl.replace("{v}", &rel.version).replace("{base}", &rel.base).replace("{url}", &rel.url).replace("{file}", &rel.filename)
}

fn str_or_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

fn fmt_list(v: Option<&Value>, rel: &Release) -> Vec<String> {
    str_or_list(v).iter().map(|t| fmt_tpl(t, rel)).collect()
}

pub async fn resolve(http: &Http, t: &Tool) -> Result<Release> {
    match tokio::time::timeout(Duration::from_secs(TOTAL_BUDGET), resolve_inner(http, t)).await {
        Ok(r) => r,
        Err(_) => bail!("{}", crate::tr!("timed_out_s_the_server", TOTAL_BUDGET)),
    }
}

async fn resolve_inner(http: &Http, t: &Tool) -> Result<Release> {
    let s = &t.source;
    let typ = t.src_type();
    let mut rel = match typ.as_str() {
        "manual" => {
            return Ok(Release { version: "manuel".into(), manual: true, page_url: t.src("page_url").unwrap_or_default(), ..Default::default() });
        }
        "fido" => {
            let url = crate::fido::get_iso_url(http, s, &app_dir()).await?;
            let fn_ = url_file_name(&url);
            let m = Regex::new(r"Win\d+_([0-9A-Za-z]+)_").unwrap().captures(&fn_).map(|c| c[1].to_string());
            Release::new(&m.unwrap_or_else(|| "?".into()), &url, &fn_, &fn_)
        }
        "github" => {
            let repo = t.src("repo").ok_or_else(|| anyhow!("{}", crate::tr!("missing_field_repo")))?;
            let r = gh_get(http, &format!("https://api.github.com/repos/{}/releases/latest", repo)).send().await?.error_for_status()?;
            let j: Value = r.json().await?;
            let rx = Rx::new(&t.src("asset_regex").unwrap_or_default()).map_err(|e| anyhow!("{}", crate::tr!("invalid_asset_regex", e)))?;
            let a = j["assets"].as_array().and_then(|a| a.iter().find(|x| rx.is_match(x["name"].as_str().unwrap_or("")))).cloned();
            let a = a.ok_or_else(|| anyhow!("{}", crate::tr!("no_file_in_the_release_2")))?;
            let name = a["name"].as_str().unwrap_or("");
            let mut rel = Release::new(j["tag_name"].as_str().unwrap_or("?").trim_start_matches('v'), a["browser_download_url"].as_str().unwrap_or(""), name, name);
            rel.size = a["size"].as_u64();
            if let Some(d) = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")) {
                rel.sha256 = Some(d.to_lowercase());
            }
            rel
        }
        "latest" => {
            let url = t.src("url").ok_or_else(|| anyhow!("{}", crate::tr!("missing_field_url")))?;
            let (h, size) = probe(http, &url, &[]).await?;
            let hv = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).filter(|s| !s.is_empty()).map(String::from);
            let ver = norm_version(&hv("last-modified").or_else(|| hv("etag")).unwrap_or_else(|| size.map(|s| s.to_string()).unwrap_or_else(|| "?".into())));
            let fn_ = url_file_name(&url);
            let mut r = Release::new(&ver, &url, &fn_, &fn_);
            r.size = size;
            r
        }
        "json" => json_source(http, s).await?,
        "static" => {
            let url = t.src("url").ok_or_else(|| anyhow!("{}", crate::tr!("missing_field_url")))?;
            let fn_ = url_file_name(&url);
            let mut r = Release::new(&t.src("version").unwrap_or_default(), &url, &fn_, &fn_);
            r.alt = str_or_list(s.get("alt_urls"));
            r
        }
        "scrape" => match scrape(http, s, t).await {
            Ok(r) => r,
            Err(e) => {
                let Some(fb) = s.get("fallback").and_then(|f| f.as_object()) else { return Err(e) };
                let mut merged = s.as_object().cloned().unwrap_or_default();
                merged.remove("fallback");
                for (k, v) in fb {
                    merged.insert(k.clone(), v.clone());
                }
                scrape(http, &Value::Object(merged), t).await?
            }
        },
        other => bail!("{}", crate::tr!("unknown_source_type", other)),
    };
    rel.archive = t.archive.clone();
    rel.md5 = t.checksum.get("md5").and_then(|m| m.as_str()).map(|m| m.to_lowercase()).filter(|m| !m.is_empty());
    if rel.sha256.is_none() {
        match tokio::time::timeout(Duration::from_secs(HASH_BUDGET), fetch_hash(http, &t.checksum, &mut rel)).await {
            Ok(Ok(h)) => rel.sha256 = h,
            Ok(Err(_)) => rel.sha256 = None,
            Err(_) => {
                rel.sha256 = None;
                if t.checksum.get("gpg").map(|g| !g.is_null()).unwrap_or(false) && rel.gpg.is_none() {
                    rel.gpg = Some(("unknown".into(), crate::tr!("timed_out_s", HASH_BUDGET)));
                }
            }
        }
    }
    if rel.size.is_none() && !rel.url.is_empty() {
        if let Ok(Ok((_, sz))) = tokio::time::timeout(Duration::from_secs(SIZE_BUDGET), probe(http, &rel.url, &rel.alt)).await {
            rel.size = sz;
        }
    }
    Ok(rel)
}

fn walk<'a>(obj: &'a Value, path: &str) -> Result<&'a Value> {
    let mut cur = obj;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        cur = match cur {
            Value::Array(a) => a.get(part.parse::<usize>()?).ok_or_else(|| anyhow!("{}", crate::tr!("index_not_found", part)))?,
            _ => cur.get(part).ok_or_else(|| anyhow!("{}", crate::tr!("key_not_found", part)))?,
        };
    }
    Ok(cur)
}

fn pystr(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True".into() } else { "False".into() },
        Some(Value::Number(n)) => n.to_string(),
        Some(o) => o.to_string(),
    }
}

async fn json_source(http: &Http, s: &Value) -> Result<Release> {
    let url = str_or_list(s.get("url"));
    let data = get_any(http, &url).await?.json()?;
    let items = walk(&data, s.get("item").and_then(|x| x.as_str()).unwrap_or(""))?;
    let items: Vec<&Value> = match items {
        Value::Array(a) => a.iter().collect(),
        o => vec![o],
    };
    let where_ = s.get("where").and_then(|w| w.as_object());
    let where_rx = s.get("where_regex").and_then(|w| w.as_object());
    let mut ok: Vec<&Value> = Vec::new();
    'items: for i in items {
        for (k, v) in where_.into_iter().flatten() {
            if pystr(i.get(k)) != pystr(Some(v)) {
                continue 'items;
            }
        }
        for (k, rx) in where_rx.into_iter().flatten() {
            let r = Rx::new(rx.as_str().unwrap_or("")).map_err(|e| anyhow!("{}", crate::tr!("invalid_where_regex", e)))?;
            let val = if i.get(k).is_some() { pystr(i.get(k)) } else { String::new() };
            if !r.is_match(&val) {
                continue 'items;
            }
        }
        ok.push(i);
    }
    if ok.is_empty() {
        bail!("{}", crate::tr!("no_json_entry_matches_the"));
    }
    let (it, mut ver): (&Value, String);
    if let Some(vk) = s.get("version_key").and_then(|v| v.as_str()) {
        let vers: Vec<String> = ok.iter().map(|x| pystr(x.get(vk))).collect();
        let best = max_by_vkey(vers.iter()).cloned().unwrap_or_default();
        let idx = vers.iter().position(|v| *v == best).unwrap_or(0);
        it = ok[idx];
        ver = best;
    } else {
        it = ok[0];
        ver = String::new();
    }
    let f = match s.get("file").and_then(|f| f.as_str()) {
        Some(p) => walk(it, p)?,
        None => it,
    };
    let url_key = s.get("url_key").and_then(|k| k.as_str()).unwrap_or("url");
    let url = f.get(url_key).and_then(|u| u.as_str()).ok_or_else(|| anyhow!("{}", crate::tr!("key_not_found_2", url_key)))?.to_string();
    let fn_ = url_file_name(&url);
    if ver.is_empty() {
        ver = match s.get("version_path").and_then(|p| p.as_str()).and_then(|p| walk(&data, p).ok()) {
            Some(v) => pystr(Some(v)),
            None => Regex::new(r"\d+(?:\.\d+)+").unwrap().find(&fn_).map(|m| m.as_str().to_string()).unwrap_or_else(|| "?".into()),
        };
    }
    let mut rel = Release::new(&ver, &url, &fn_, &fn_);
    let sk = s.get("sha256_key").and_then(|k| k.as_str()).unwrap_or("sha256");
    if let Some(sha) = f.get(sk).filter(|v| !v.is_null()) {
        let sha = pystr(Some(sha));
        if !sha.is_empty() {
            rel.sha256 = Some(sha.to_lowercase());
        }
    }
    rel.size = match f.get("size") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(t)) if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) => t.parse().ok(),
        _ => None,
    };
    Ok(rel)
}

fn join_url(base: &str, link: &str) -> String {
    url::Url::parse(base).and_then(|b| b.join(link)).map(|u| u.to_string()).unwrap_or_else(|_| link.to_string())
}

async fn scrape(http: &Http, s: &Value, t: &Tool) -> Result<Release> {
    let get_str = |k: &str| s.get(k).and_then(|v| v.as_str()).map(String::from);
    let mut page = get_str("page_url").ok_or_else(|| anyhow!("{}", crate::tr!("missing_field_page_url")))?;
    if let Some(dir_rx) = get_str("dir_regex") {
        let text = http.get(&page).timeout(RESOLVE_TIMEOUT).send().await?.error_for_status()?.text().await?;
        let rx = Rx::new(&dir_rx).map_err(|e| anyhow!("{}", crate::tr!("invalid_dir_regex", e)))?;
        let mut dirs: Vec<(String, String)> = Vec::new();
        for c in rx.find_all(&text) {
            let (v, d) = (c.name("v").unwrap_or(""), c.name("d").unwrap_or(""));
            match dirs.iter_mut().find(|(k, _)| k == v) {
                Some(e) => e.1 = d.to_string(),
                None => dirs.push((v.to_string(), d.to_string())),
            }
        }
        if dirs.is_empty() {
            bail!("{}", crate::tr!("no_version_folder_found_regex"));
        }
        let best = max_by_vkey(dirs.iter().map(|(k, _)| k)).cloned().unwrap();
        let d = &dirs.iter().find(|(k, _)| *k == best).unwrap().1;
        page = join_url(&page, d);
    }
    let text = http.get(&page).timeout(RESOLVE_TIMEOUT).send().await?.error_for_status()?.text().await?;
    let rx = Rx::new(&get_str("link_regex").ok_or_else(|| anyhow!("{}", crate::tr!("missing_field_link_regex")))?).map_err(|e| anyhow!("{}", crate::tr!("invalid_link_regex", e)))?;
    let mut found: Vec<(String, String)> = Vec::new();
    for c in rx.find_all(&text) {
        let v = c.name("v").unwrap_or("").to_string();
        let whole = c.whole.clone();
        match found.iter_mut().find(|(k, _)| *k == v) {
            Some(e) => e.1 = whole,
            None => found.push((v, whole)),
        }
    }
    if found.is_empty() {
        bail!("{}", crate::tr!("no_file_found_on", page));
    }
    let v = max_by_vkey(found.iter().map(|(k, _)| k)).cloned().unwrap();
    let link = found.iter().find(|(k, _)| *k == v).unwrap().1.clone();
    let fn_ = match get_str("filename_template") {
        Some(tpl) => tpl.replace("{v}", &v),
        None => url_file_name(&link),
    };
    let sub = |x: &str| x.replace("{v}", &v).replace("{file}", &fn_);
    let mut urls: Vec<String> = str_or_list(s.get("url_template")).iter().map(|x| sub(x)).collect();
    if urls.is_empty() {
        urls.push(join_url(&page, &link));
    }
    let mut alt: Vec<String> = urls[1..].to_vec();
    alt.extend(str_or_list(s.get("alt_urls")).iter().map(|a| sub(a)));
    let iso: String = if t.archive.as_deref() == Some("zip") { fn_.chars().take(fn_.chars().count().saturating_sub(4)).collect() } else { fn_.clone() };
    let mut rel = Release::new(&v, &urls[0], &fn_, &iso);
    rel.base = page;
    rel.alt = alt;
    Ok(rel)
}

pub async fn fetch_hash(http: &Http, c: &Value, rel: &mut Release) -> Result<Option<String>> {
    let typ = c.get("type").and_then(|t| t.as_str()).unwrap_or("none");
    match typ {
        "static" => Ok(c.get("sha256").and_then(|h| h.as_str()).map(|h| h.to_lowercase()).filter(|h| !h.is_empty())),
        "sums_file" => {
            let urls = fmt_list(c.get("url_template").or_else(|| c.get("url")), rel);
            let r = get_any(http, &urls).await?;
            let text = r.text();
            let rx = Regex::new(r"^([0-9a-fA-F]{64})\s+\*?(\S+)").unwrap();
            let mut h = None;
            for line in text.lines() {
                if let Some(m) = rx.captures(line) {
                    if m[2].rsplit('/').next().unwrap_or("") == rel.filename {
                        h = Some(m[1].to_lowercase());
                        break;
                    }
                }
            }
            if let Some(g) = c.get("gpg").filter(|g| g.is_object()) {
                rel.gpg = Some(check_gpg(http, g, &r.content, rel).await);
            }
            Ok(h)
        }
        "sidecar" => {
            let urls = fmt_list(c.get("url_template"), rel);
            let r = get_any(http, &urls).await?;
            Ok(Regex::new(r"\b[0-9a-fA-F]{64}\b").unwrap().find(&r.text()).map(|m| m.as_str().to_lowercase()))
        }
        _ => Ok(None),
    }
}

async fn fetch_key(http: &Http, fp: &str) -> Vec<u8> {
    for tpl in KEYSERVERS {
        if let Ok(r) = http.get(&tpl.replace("{fp}", fp)).timeout(RESOLVE_TIMEOUT).send().await {
            if r.status().as_u16() == 200 {
                if let Ok(b) = r.bytes().await {
                    if b.windows(9).take(200).any(|w| w == b"BEGIN PGP") {
                        return b.to_vec();
                    }
                }
            }
        }
    }
    Vec::new()
}

async fn check_gpg(http: &Http, g: &Value, data: &[u8], rel: &Release) -> (String, String) {
    let fps: Vec<String> = g.get("fingerprints").and_then(|f| f.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let sig_urls = fmt_list(g.get("sig_url_template"), rel);
    let sig_fut = get_any(http, &sig_urls);
    let keys_fut = async {
        if let Some(ku) = g.get("key_url").and_then(|k| k.as_str()) {
            let r = http.get(ku).timeout(RESOLVE_TIMEOUT).send().await?.error_for_status()?;
            Ok::<Vec<u8>, anyhow::Error>(r.bytes().await?.to_vec())
        } else {
            let all = futures_util::future::join_all(fps.iter().map(|fp| fetch_key(http, fp))).await;
            Ok(all.concat())
        }
    };
    let (sig, keys) = tokio::join!(sig_fut, keys_fut);
    let (sig, keys) = match (sig, keys) {
        (Ok(s), Ok(k)) => (s, k),
        (Err(e), _) | (_, Err(e)) => return ("unknown".into(), e.to_string()),
    };
    let want = if fps.is_empty() { None } else { Some(fps.as_slice()) };
    match verify_detached(data, &sig.content, &keys, want) {
        Ok(fp) => ("ok".into(), fp),
        Err(GpgErr::Bad(m)) => ("bad".into(), m),
        Err(GpgErr::Unknown(m)) => ("unknown".into(), m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_parses() {
        let (iso, tools) = load_catalog(None).unwrap();
        assert_eq!(iso, "ISO");
        assert!(!tools.is_empty());
        let ids: std::collections::HashSet<_> = tools.iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids.len(), tools.len());
        for t in &tools {
            for k in ["link_regex", "dir_regex", "asset_regex"] {
                if let Some(r) = t.src(k) {
                    Rx::new(&r).unwrap_or_else(|e| panic!("{} {}: {}", t.id, k, e));
                }
            }
            if let Some(l) = &t.local_regex {
                Rx::new(l).unwrap_or_else(|e| panic!("{} local_regex: {}", t.id, e));
            }
        }
    }

    #[test]
    fn local_regex_deduced() {
        let (_, tools) = load_catalog(None).unwrap();
        let ubuntu = tools.iter().find(|t| t.id == "ubuntu-lts").unwrap();
        assert!(ubuntu.local_rx().unwrap().is_match("ubuntu-26.04-desktop-amd64.iso"));
        let mem = tools.iter().find(|t| t.id == "memtest86plus").unwrap();
        assert!(mem.local_rx().unwrap().is_match("mt86plus_8.00_64.iso"));
    }

    #[test]
    fn roundtrip_user_json() {
        let (_, tools) = load_catalog(None).unwrap();
        for t in &tools {
            let again = Tool::from_json(&t.to_json()).unwrap();
            assert_eq!(again.to_json(), t.to_json());
            assert_eq!(again.local_regex, t.local_regex);
        }
    }

    #[test]
    fn version_keys() {
        assert!(vkey("24.04.2") > vkey("24.04"));
        assert!(vkey("10.0") > vkey("9.9"));
        let v = vec!["1.0".to_string(), "1.00".to_string()];
        assert_eq!(max_by_vkey(v.iter()).unwrap(), "1.0");
    }

    #[test]
    fn http_date() {
        assert_eq!(norm_version("Tue, 15 Nov 1994 08:12:31 GMT"), "1994-11-15");
        assert_eq!(norm_version("1.2.3"), "1.2.3");
    }
}
