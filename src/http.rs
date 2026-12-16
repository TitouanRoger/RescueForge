use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::{Client, RequestBuilder};
use std::time::Duration;

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36 RescueForge/1.0";
pub const RESOLVE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Http {
    pub c: Client,
}

impl Http {
    pub fn new() -> Http {
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_static(UA));
        h.insert(ACCEPT, HeaderValue::from_static("*/*"));
        let c = Client::builder()
            .default_headers(h)
            .redirect(reqwest::redirect::Policy::limited(20))
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            .build()
            .expect("client HTTP");
        Http { c }
    }

    fn sf(url: &str, rb: RequestBuilder) -> RequestBuilder {
        match url::Url::parse(url) {
            Ok(u) if u.host_str().map(|h| h.ends_with("sourceforge.net")).unwrap_or(false) => {
                rb.header(USER_AGENT, "Wget/1.21.4")
            }
            _ => rb,
        }
    }

    pub fn get(&self, url: &str) -> RequestBuilder {
        Self::sf(url, self.c.get(url))
    }

    pub fn head(&self, url: &str) -> RequestBuilder {
        Self::sf(url, self.c.head(url))
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}
