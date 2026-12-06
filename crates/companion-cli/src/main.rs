use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, ValueEnum};
use companion_protocol::{AppConfig, RunMode};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliMode {
    All,
    Agent,
    Server,
}

impl From<CliMode> for RunMode {
    fn from(value: CliMode) -> Self {
        match value {
            CliMode::All => RunMode::All,
            CliMode::Agent => RunMode::Agent,
            CliMode::Server => RunMode::Server,
        }
    }
}

#[derive(Debug, Parser)]
#[command(name = "game-companion", about = "Linux & Steam Deck AI Game Companion")]
struct Args {
    /// 运行模式: all (单机一体) | agent (边缘采集瘦客户端) | server (PC/NAS 推理中心)
    #[arg(long, value_enum)]
    mode: Option<CliMode>,

    /// TOML 配置文件路径
    #[arg(long)]
    config: Option<PathBuf>,

    /// 覆盖服务端监听地址 (例如 0.0.0.0:38420)
    #[arg(long)]
    bind: Option<String>,

    /// 覆盖 Agent 连接的远程服务端 WS 地址
    #[arg(long)]
    server_url: Option<String>,

    /// 覆盖本地数据目录（默认 ~/.local/share/game-companion，支持 Docker 挂载 /data）
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// 直接指定 SQLite 数据库文件路径
    #[arg(long)]
    db_path: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,companion_server=debug,companion_agent=debug")),
        )
        .init();

    let args = Args::parse();
    let mut config = load_config(args.config.as_deref())?;

    if let Some(mode) = args.mode {
        config.mode = mode.into();
    }
    if let Some(bind) = args.bind {
        config.server.bind_addr = bind;
    }
    if let Some(server_url) = args.server_url {
        config.agent.server_url = server_url;
    }
    if let Some(data_dir) = args.data_dir {
        config.server.data_dir = Some(data_dir.to_string_lossy().to_string());
    }
    if let Some(db_path) = args.db_path {
        config.server.db_path = Some(db_path.to_string_lossy().to_string());
    }

    tracing::info!(mode = ?config.mode, bind = %config.server.bind_addr, "starting game-companion");

    match config.mode {
        RunMode::Server => {
            companion_server::run_server(config).await?;
        }
        RunMode::Agent => {
            companion_agent::run_agent(config.agent).await?;
        }
        RunMode::All => {
            let server_cfg = config.clone();
            let mut agent_cfg = config.agent.clone();
            if agent_cfg.server_url.is_empty() {
                agent_cfg.server_url = format!("ws://{}/ws/agent", config.server.bind_addr);
            }

            let server_task = tokio::spawn(async move { companion_server::run_server(server_cfg).await });
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let agent_task = tokio::spawn(async move { companion_agent::run_agent(agent_cfg).await });

            tokio::select! {
                res = server_task => { res??; }
                res = agent_task => { res??; }
            }
        }
    }

    Ok(())
}

fn load_config(path: Option<&std::path::Path>) -> Result<AppConfig> {
    if let Some(p) = path {
        let content = std::fs::read_to_string(p)?;
        return Ok(toml::from_str(&content)?);
    }
    Ok(AppConfig::default())
}
