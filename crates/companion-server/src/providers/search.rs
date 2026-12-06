use anyhow::Result;
use async_trait::async_trait;

#[derive(Debug, Clone)]
pub struct SearchSnippet {
    pub title: String,
    pub url: String,
    pub content: String,
}

/// 攻略检索慢脑抽象（支持 NAS 自建 SearXNG / Tavily / Brave / 本地 Wiki RAG）
#[async_trait]
pub trait SearchProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchSnippet>>;
}

pub struct DisabledSearchProvider;

#[async_trait]
impl SearchProvider for DisabledSearchProvider {
    fn name(&self) -> &'static str {
        "disabled"
    }

    async fn search(&self, _query: &str, _max_results: usize) -> Result<Vec<SearchSnippet>> {
        Ok(Vec::new())
    }
}
