use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::ProjectDirs;

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub db_path: PathBuf,
    pub models_dir: PathBuf,
}

impl AppPaths {
    /// 按优先级解析本地存储目录：
    /// 1. 显式参数 override_db_path / override_data_dir
    /// 2. 环境变量 COMPANION_DATA_DIR（适合 NAS / Docker 单卷挂载，例如 /data）
    /// 3. 标准 Linux XDG 目录（~/.local/share/game-companion 等，天然兼容 SteamOS 只读根分区）
    pub fn resolve(override_data_dir: Option<&str>, override_db_path: Option<&str>) -> Result<Self> {
        let project = ProjectDirs::from("dev", "gamecompanion", "game-companion")
            .context("unable to determine XDG project directories")?;

        let env_data_dir = std::env::var("COMPANION_DATA_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let data_dir = override_data_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_tilde)
            .or_else(|| env_data_dir.as_deref().map(expand_tilde))
            .unwrap_or_else(|| project.data_dir().to_path_buf());

        let config_dir = project.config_dir().to_path_buf();
        let cache_dir = project.cache_dir().to_path_buf();
        let models_dir = data_dir.join("models");

        let db_path = override_db_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_tilde)
            .unwrap_or_else(|| data_dir.join("companion.db"));

        Ok(Self {
            data_dir,
            config_dir,
            cache_dir,
            db_path,
            models_dir,
        })
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir)
            .with_context(|| format!("failed to create data_dir {}", self.data_dir.display()))?;
        if let Some(parent) = self.db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create db parent {}", parent.display()))?;
            }
        }
        Ok(())
    }
}

pub fn restrict_file_permissions_0600(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}
