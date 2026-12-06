pub mod api;
pub mod brain;
pub mod models;
pub mod proactive;
pub mod providers;
pub mod tools;

use anyhow::Result;
use companion_protocol::AppConfig;

pub async fn run_server(config: AppConfig) -> Result<()> {
    api::serve(config).await
}
