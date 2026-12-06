use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use companion_protocol::SearchConfig;
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Clone)]
pub struct SearchSnippet {
    pub title: String,
    pub url: String,
    pub content: String,
}

/// 攻略检索慢脑抽象（支持 Tavily / NAS 自建 SearXNG / Brave / 博查 Bocha，可在 UI 热切换）
#[async_trait]
pub trait SearchProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn is_configured(&self) -> bool {
        true
    }
    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchSnippet>>;
}

pub fn build_search_provider(cfg: &SearchConfig) -> Arc<dyn SearchProvider> {
    let kind = cfg.kind.trim().to_ascii_lowercase();
    match kind.as_str() {
        "" | "disabled" | "none" => Arc::new(DisabledSearchProvider::new("disabled")),
        "tavily" => match TavilySearchProvider::from_config(cfg) {
            Ok(p) => {
                tracing::info!(endpoint = %p.endpoint, "initialized TavilySearchProvider");
                Arc::new(p)
            }
            Err(err) => {
                tracing::warn!(error = %err, "Tavily search unconfigured; falling back to disabled");
                Arc::new(DisabledSearchProvider::new("tavily_unconfigured"))
            }
        },
        "searxng" => match SearxngSearchProvider::from_config(cfg) {
            Ok(p) => {
                tracing::info!(base_url = %p.base_url, "initialized SearxngSearchProvider");
                Arc::new(p)
            }
            Err(err) => {
                tracing::warn!(error = %err, "SearXNG search unconfigured; falling back to disabled");
                Arc::new(DisabledSearchProvider::new("searxng_unconfigured"))
            }
        },
        "brave" => match BraveSearchProvider::from_config(cfg) {
            Ok(p) => {
                tracing::info!(endpoint = %p.endpoint, "initialized BraveSearchProvider");
                Arc::new(p)
            }
            Err(err) => {
                tracing::warn!(error = %err, "Brave search unconfigured; falling back to disabled");
                Arc::new(DisabledSearchProvider::new("brave_unconfigured"))
            }
        },
        "bocha" => match BochaSearchProvider::from_config(cfg) {
            Ok(p) => {
                tracing::info!(endpoint = %p.endpoint, "initialized BochaSearchProvider");
                Arc::new(p)
            }
            Err(err) => {
                tracing::warn!(error = %err, "Bocha search unconfigured; falling back to disabled");
                Arc::new(DisabledSearchProvider::new("bocha_unconfigured"))
            }
        },
        other => {
            tracing::warn!(kind = other, "unknown search provider kind; falling back to disabled");
            Arc::new(DisabledSearchProvider::new("unknown"))
        }
    }
}

pub struct DisabledSearchProvider {
    label: &'static str,
}

impl Default for DisabledSearchProvider {
    fn default() -> Self {
        Self { label: "disabled" }
    }
}

impl DisabledSearchProvider {
    pub fn new(label: &'static str) -> Self {
        Self { label }
    }
}

#[async_trait]
impl SearchProvider for DisabledSearchProvider {
    fn name(&self) -> &'static str {
        self.label
    }

    fn is_configured(&self) -> bool {
        false
    }

    async fn search(&self, _query: &str, _max_results: usize) -> Result<Vec<SearchSnippet>> {
        Ok(Vec::new())
    }
}

/// 1. Tavily Search API（免费 1000 次/月，专为 LLM 返回清洗后的攻略正文片段）
pub struct TavilySearchProvider {
    client: reqwest::Client,
    endpoint: String,
    api_key: String,
}

#[derive(Deserialize)]
struct TavilyResponse {
    #[serde(default)]
    answer: Option<String>,
    #[serde(default)]
    results: Vec<TavilyResultItem>,
}

#[derive(Deserialize)]
struct TavilyResultItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    content: String,
}

impl TavilySearchProvider {
    pub fn from_config(cfg: &SearchConfig) -> Result<Self> {
        let api_key = resolve_secret(cfg.api_key.as_deref(), cfg.api_key_env.as_deref(), "TAVILY_API_KEY")
            .context("Tavily requires api_key or TAVILY_API_KEY env")?;
        let base = cfg
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.tavily.com/search");
        let endpoint = if base.ends_with("/search") {
            base.to_string()
        } else {
            format!("{}/search", base.trim_end_matches('/'))
        };
        Ok(Self {
            client: build_http_client(),
            endpoint,
            api_key,
        })
    }

    fn parse_response(resp: TavilyResponse, max_results: usize) -> Vec<SearchSnippet> {
        let mut out = Vec::new();
        if let Some(ans) = resp.answer.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            out.push(SearchSnippet {
                title: "综合摘要 (Tavily)".to_string(),
                url: String::new(),
                content: truncate_chars(&ans, 900),
            });
        }
        for item in resp.results.into_iter().take(max_results) {
            out.push(SearchSnippet {
                title: item.title.trim().to_string(),
                url: item.url.trim().to_string(),
                content: truncate_chars(item.content.trim(), 900),
            });
        }
        out
    }
}

#[async_trait]
impl SearchProvider for TavilySearchProvider {
    fn name(&self) -> &'static str {
        "tavily"
    }

    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchSnippet>> {
        let resp = self
            .client
            .post(&self.endpoint)
            .json(&json!({
                "api_key": self.api_key,
                "query": query,
                "search_depth": "basic",
                "include_answer": true,
                "max_results": max_results.clamp(1, 8),
            }))
            .send()
            .await
            .context("Tavily HTTP request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("Tavily HTTP {status}: {}", truncate_chars(&body, 300));
        }
        let parsed: TavilyResponse = resp.json().await.context("invalid Tavily JSON")?;
        Ok(Self::parse_response(parsed, max_results))
    }
}

/// 2. SearXNG（本机 / NAS Docker 自建，完全免费无额度限制）
pub struct SearxngSearchProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
}

#[derive(Deserialize)]
struct SearxngResponse {
    #[serde(default)]
    results: Vec<SearxngItem>,
}

#[derive(Deserialize)]
struct SearxngItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    content: String,
}

impl SearxngSearchProvider {
    pub fn from_config(cfg: &SearchConfig) -> Result<Self> {
        let base_url = cfg
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("SearXNG requires base_url (e.g. http://127.0.0.1:8080)")?
            .trim_end_matches('/')
            .to_string();
        let api_key = resolve_secret(cfg.api_key.as_deref(), cfg.api_key_env.as_deref(), "SEARXNG_API_KEY");
        Ok(Self {
            client: build_http_client(),
            base_url,
            api_key,
        })
    }

    fn parse_response(resp: SearxngResponse, max_results: usize) -> Vec<SearchSnippet> {
        resp.results
            .into_iter()
            .take(max_results)
            .map(|item| SearchSnippet {
                title: item.title.trim().to_string(),
                url: item.url.trim().to_string(),
                content: truncate_chars(item.content.trim(), 700),
            })
            .collect()
    }
}

#[async_trait]
impl SearchProvider for SearxngSearchProvider {
    fn name(&self) -> &'static str {
        "searxng"
    }

    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchSnippet>> {
        let endpoint = if self.base_url.ends_with("/search") {
            self.base_url.clone()
        } else {
            format!("{}/search", self.base_url)
        };
        let url = reqwest::Url::parse_with_params(
            &endpoint,
            &[("q", query), ("format", "json"), ("language", "auto")],
        )
        .context("invalid SearXNG URL")?;
        let mut req = self.client.get(url);
        if let Some(ref key) = self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.context("SearXNG HTTP request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("SearXNG HTTP {status}: {}", truncate_chars(&body, 300));
        }
        let parsed: SearxngResponse = resp
            .json()
            .await
            .context("invalid SearXNG JSON (make sure formats: [html, json] is enabled in settings.yml)")?;
        Ok(Self::parse_response(parsed, max_results))
    }
}

/// 3. Brave Search API（免费 2000 次/月，英文 Wiki / Reddit / Steam 社区表现极佳）
pub struct BraveSearchProvider {
    client: reqwest::Client,
    endpoint: String,
    api_key: String,
}

#[derive(Deserialize)]
struct BraveResponse {
    #[serde(default)]
    web: Option<BraveWebBlock>,
}

#[derive(Deserialize)]
struct BraveWebBlock {
    #[serde(default)]
    results: Vec<BraveResultItem>,
}

#[derive(Deserialize)]
struct BraveResultItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    description: String,
}

impl BraveSearchProvider {
    pub fn from_config(cfg: &SearchConfig) -> Result<Self> {
        let api_key = resolve_secret(cfg.api_key.as_deref(), cfg.api_key_env.as_deref(), "BRAVE_API_KEY")
            .context("Brave Search requires api_key or BRAVE_API_KEY env")?;
        let endpoint = cfg
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.search.brave.com/res/v1/web/search")
            .to_string();
        Ok(Self {
            client: build_http_client(),
            endpoint,
            api_key,
        })
    }

    fn parse_response(resp: BraveResponse, max_results: usize) -> Vec<SearchSnippet> {
        resp.web
            .map(|w| w.results)
            .unwrap_or_default()
            .into_iter()
            .take(max_results)
            .map(|item| SearchSnippet {
                title: item.title.trim().to_string(),
                url: item.url.trim().to_string(),
                content: truncate_chars(&strip_html_to_text(&item.description), 700),
            })
            .collect()
    }
}

#[async_trait]
impl SearchProvider for BraveSearchProvider {
    fn name(&self) -> &'static str {
        "brave"
    }

    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchSnippet>> {
        let count_str = max_results.clamp(1, 8).to_string();
        let url = reqwest::Url::parse_with_params(
            &self.endpoint,
            &[("q", query), ("count", count_str.as_str())],
        )
        .context("invalid Brave Search URL")?;
        let resp = self
            .client
            .get(url)
            .header("Accept", "application/json")
            .header("X-Subscription-Token", &self.api_key)
            .send()
            .await
            .context("Brave Search HTTP request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("Brave Search HTTP {status}: {}", truncate_chars(&body, 300));
        }
        let parsed: BraveResponse = resp.json().await.context("invalid Brave Search JSON")?;
        Ok(Self::parse_response(parsed, max_results))
    }
}

/// 4. 博查 Bocha Web Search API（国内直连，对游民星空 / B站专栏 / NGA / 灰机 Wiki 等中文游戏站收录好）
pub struct BochaSearchProvider {
    client: reqwest::Client,
    endpoint: String,
    api_key: String,
}

#[derive(Deserialize)]
struct BochaResponse {
    #[serde(default)]
    data: Option<BochaData>,
}

#[derive(Deserialize)]
struct BochaData {
    #[serde(default, rename = "webPages")]
    web_pages: Option<BochaWebPages>,
}

#[derive(Deserialize)]
struct BochaWebPages {
    #[serde(default)]
    value: Vec<BochaPageItem>,
}

#[derive(Deserialize)]
struct BochaPageItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    snippet: String,
}

impl BochaSearchProvider {
    pub fn from_config(cfg: &SearchConfig) -> Result<Self> {
        let api_key = resolve_secret(cfg.api_key.as_deref(), cfg.api_key_env.as_deref(), "BOCHA_API_KEY")
            .context("Bocha Search requires api_key or BOCHA_API_KEY env")?;
        let base = cfg
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.bochaai.com/v1/web-search");
        let endpoint = if base.ends_with("/web-search") {
            base.to_string()
        } else {
            format!("{}/web-search", base.trim_end_matches('/'))
        };
        Ok(Self {
            client: build_http_client(),
            endpoint,
            api_key,
        })
    }

    fn parse_response(resp: BochaResponse, max_results: usize) -> Vec<SearchSnippet> {
        resp.data
            .and_then(|d| d.web_pages)
            .map(|p| p.value)
            .unwrap_or_default()
            .into_iter()
            .take(max_results)
            .map(|item| {
                let text = item
                    .summary
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(item.snippet.trim());
                SearchSnippet {
                    title: item.name.trim().to_string(),
                    url: item.url.trim().to_string(),
                    content: truncate_chars(text, 900),
                }
            })
            .collect()
    }
}

#[async_trait]
impl SearchProvider for BochaSearchProvider {
    fn name(&self) -> &'static str {
        "bocha"
    }

    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchSnippet>> {
        let resp = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .json(&json!({
                "query": query,
                "summary": true,
                "count": max_results.clamp(1, 8),
            }))
            .send()
            .await
            .context("Bocha Search HTTP request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("Bocha Search HTTP {status}: {}", truncate_chars(&body, 300));
        }
        let parsed: BochaResponse = resp.json().await.context("invalid Bocha Search JSON")?;
        Ok(Self::parse_response(parsed, max_results))
    }
}

/// 抓取指定攻略网页并清洗为紧凑纯文本（带协议/内网 SSRF 防护、体积上限与超时）
pub async fn fetch_guide_webpage(url: &str, max_chars: usize) -> Result<String> {
    let parsed = validate_public_http_url(url)?;
    let client = build_http_client();
    let resp = client
        .get(parsed)
        .header(
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) GameCompanion/0.1",
        )
        .header("Accept", "text/html,text/plain,application/xhtml+xml;q=0.9,*/*;q=0.1")
        .send()
        .await
        .context("failed to fetch guide webpage")?;

    if !resp.status().is_success() {
        bail!("webpage returned HTTP {}", resp.status());
    }

    let bytes = resp.bytes().await.context("failed to read webpage body")?;
    let capped = if bytes.len() > 512 * 1024 {
        &bytes[..512 * 1024]
    } else {
        &bytes[..]
    };
    let html = String::from_utf8_lossy(capped);
    let cleaned = strip_html_to_text(&html);
    if cleaned.is_empty() {
        bail!("webpage contained no readable text content");
    }
    Ok(truncate_chars(&cleaned, max_chars.clamp(400, 6000)))
}

pub fn validate_public_http_url(raw: &str) -> Result<reqwest::Url> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed).context("invalid URL")?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => bail!("unsupported URL scheme '{other}'; only http/https allowed"),
    }
    let host = parsed
        .host_str()
        .context("URL missing host")?
        .to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        bail!("refusing to fetch local/internal host '{host}'");
    }
    if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>() {
        if is_non_public_ip(ip) {
            bail!("refusing to fetch private/loopback IP '{ip}'");
        }
    }
    Ok(parsed)
}

fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
    }
}

/// 轻量 HTML 正文清洗器：剔除 script/style/nav/footer/svg 块、去除标签、解码常见实体并压缩空白
pub fn strip_html_to_text(html: &str) -> String {
    let mut cleaned = html.to_string();
    for tag in ["script", "style", "noscript", "svg", "nav", "footer", "aside"] {
        cleaned = strip_tag_block(&cleaned, tag);
    }

    let mut text = String::with_capacity(cleaned.len() / 2);
    let mut in_tag = false;
    let mut last_was_space = true;

    for ch in cleaned.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !last_was_space {
                    text.push(' ');
                    last_was_space = true;
                }
            }
            '>' => {
                in_tag = false;
            }
            _ if !in_tag => {
                if ch.is_whitespace() {
                    if !last_was_space {
                        text.push(if ch == '\n' { '\n' } else { ' ' });
                        last_was_space = true;
                    }
                } else {
                    text.push(ch);
                    last_was_space = false;
                }
            }
            _ => {}
        }
    }

    let decoded = decode_basic_entities(&text);
    // 进一步压缩多余空行
    let mut lines = Vec::new();
    for line in decoded.lines() {
        let t = line.trim();
        if !t.is_empty() {
            lines.push(t);
        }
    }
    lines.join("\n")
}

fn strip_tag_block(input: &str, tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_start) = lower[cursor..].find(&open_pat) {
        let start = cursor + rel_start;
        out.push_str(&input[cursor..start]);
        if let Some(rel_end) = lower[start..].find(&close_pat) {
            cursor = start + rel_end + close_pat.len();
        } else {
            // 未闭合标签直接跳过剩余部分
            cursor = input.len();
            break;
        }
    }
    if cursor < input.len() {
        out.push_str(&input[cursor..]);
    }
    out
}

fn decode_basic_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn resolve_secret(stored: Option<&str>, env_name: Option<&str>, default_env: &str) -> Option<String> {
    if let Some(k) = stored.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(k.to_string());
    }
    let env_key = env_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_env);
    std::env::var(env_key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_stripper_removes_scripts_and_preserves_guide_text() {
        let html = r#"
            <html><head><style>.x{color:red}</style></head>
            <body>
              <nav>首页 登录</nav>
              <script>console.log("ignore")</script>
              <article><h1>玛莲妮亚水鸟乱舞躲法</h1><p>看到她起跳立刻向后跑 &amp; 翻滚两次。</p></article>
              <footer>Copyright</footer>
            </body></html>
        "#;
        let text = strip_html_to_text(html);
        assert!(text.contains("玛莲妮亚水鸟乱舞躲法"));
        assert!(text.contains("看到她起跳立刻向后跑 & 翻滚两次。"));
        assert!(!text.contains("console.log"));
        assert!(!text.contains("color:red"));
        assert!(!text.contains("Copyright"));
    }

    #[test]
    fn url_validator_blocks_private_and_local_hosts() {
        assert!(validate_public_http_url("https://eldenring.wiki.fextralife.com/Malenia").is_ok());
        assert!(validate_public_http_url("http://127.0.0.1:8080/secret").is_err());
        assert!(validate_public_http_url("http://192.168.1.10/admin").is_err());
        assert!(validate_public_http_url("http://localhost:38420").is_err());
        assert!(validate_public_http_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn all_four_search_provider_parsers_extract_snippets() {
        let tavily: TavilyResponse = serde_json::from_value(json!({
            "answer": "水鸟乱舞第一段向后疾跑，第二段向前滚。",
            "results": [{"title": "Wiki", "url": "https://example.com/1", "content": "详细招式解析"}]
        }))
        .unwrap();
        let t_res = TavilySearchProvider::parse_response(tavily, 3);
        assert_eq!(t_res.len(), 2);
        assert!(t_res[0].content.contains("水鸟乱舞"));

        let searx: SearxngResponse = serde_json::from_value(json!({
            "results": [{"title": "SearX攻略", "url": "https://example.com/2", "content": "跳劈逃课"}]
        }))
        .unwrap();
        assert_eq!(SearxngSearchProvider::parse_response(searx, 3)[0].title, "SearX攻略");

        let brave: BraveResponse = serde_json::from_value(json!({
            "web": {"results": [{"title": "Brave Guide", "url": "https://example.com/3", "description": "<b>Freeze pot</b> cancels it"}]}
        }))
        .unwrap();
        let b_res = BraveSearchProvider::parse_response(brave, 3);
        assert_eq!(b_res[0].content, "Freeze pot cancels it");

        let bocha: BochaResponse = serde_json::from_value(json!({
            "data": {"webPages": {"value": [{"name": "游民攻略", "url": "https://example.com/4", "summary": "带冰冻壶打断起跳"}]}}
        }))
        .unwrap();
        assert!(BochaSearchProvider::parse_response(bocha, 3)[0].content.contains("冰冻壶"));
    }
}
