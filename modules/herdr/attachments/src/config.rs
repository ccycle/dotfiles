use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::model::PickerMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForgeCli {
    Gh,
    Fj,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeConfig {
    pub cli: ForgeCli,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncConfig {
    pub on_focus: bool,
    pub ttl_seconds: i64,
    pub show_progress: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PickerConfig {
    pub default_mode: PickerMode,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub sync: SyncConfig,
    pub picker: PickerConfig,
    pub forges: BTreeMap<String, ForgeConfig>,
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(explicit) = env::var("HERDR_ATTACHMENTS_CONFIG")
            && !explicit.is_empty()
        {
            return PathBuf::from(explicit);
        }
        if let Ok(plugin_dir) = env::var("HERDR_PLUGIN_CONFIG_DIR")
            && !plugin_dir.is_empty()
        {
            return PathBuf::from(plugin_dir).join("config.toml");
        }
        let xdg = env::var("XDG_CONFIG_HOME").ok().filter(|v| !v.is_empty());
        let base = match xdg {
            Some(dir) => PathBuf::from(dir),
            None => {
                let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
                PathBuf::from(home).join(".config")
            }
        };
        base.join("herdr")
            .join("plugins")
            .join("config")
            .join("herdr-attachments")
            .join("config.toml")
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path).map_err(|e| {
            format!(
                "missing or unreadable config file {}: {e}",
                path.display()
            )
        })?;
        Self::parse(&raw, path)
    }

    pub fn load() -> Result<Self, String> {
        let path = Self::config_path();
        Self::load_from(&path)
    }

    pub fn parse(raw: &str, path: &Path) -> Result<Self, String> {
        let mut cfg: Self = toml::from_str(raw)
            .map_err(|e| format!("invalid config {}: {e}", path.display()))?;
        if cfg.sync.ttl_seconds < 0 {
            return Err(format!(
                "invalid config {}: sync.ttl_seconds must be >= 0",
                path.display()
            ));
        }
        if cfg.forges.is_empty() {
            return Err(format!(
                "invalid config {}: forges must declare at least one forge host",
                path.display()
            ));
        }
        let normalized = cfg
            .forges
            .into_iter()
            .map(|(host, fc)| (host.to_lowercase(), fc))
            .collect();
        cfg.forges = normalized;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_CONFIG: &str = r#"
[sync]
on_focus = true
ttl_seconds = 300
show_progress = true

[picker]
default_mode = "current"

[forges."forgejo.mac-mini-m4-pro.internal"]
cli = "fj"

[forges."github.com"]
cli = "gh"
"#;

    #[test]
    fn parses_complete_config() {
        let cfg = AppConfig::parse(VALID_CONFIG, Path::new("config.toml")).unwrap();
        assert!(cfg.sync.on_focus);
        assert_eq!(cfg.sync.ttl_seconds, 300);
        assert!(cfg.sync.show_progress);
        assert_eq!(cfg.picker.default_mode, PickerMode::Current);
        assert_eq!(cfg.forges["github.com"].cli, ForgeCli::Gh);
        assert_eq!(
            cfg.forges["forgejo.mac-mini-m4-pro.internal"].cli,
            ForgeCli::Fj
        );
    }

    #[test]
    fn rejects_missing_required_keys() {
        for missing in [
            "on_focus = true\n",
            "ttl_seconds = 300\n",
            "show_progress = true\n",
            "default_mode = \"current\"\n",
        ] {
            let trimmed = VALID_CONFIG.replace(missing, "");
            assert!(
                AppConfig::parse(&trimmed, Path::new("config.toml")).is_err(),
                "expected error when omitting {missing:?}"
            );
        }
        let no_forges = r#"
[sync]
on_focus = true
ttl_seconds = 300
show_progress = true

[picker]
default_mode = "current"

[forges]
"#;
        assert!(AppConfig::parse(no_forges, Path::new("config.toml")).is_err());
    }

    #[test]
    fn rejects_unknown_keys() {
        let with_typo = format!("{VALID_CONFIG}\nunknown_flag = true\n");
        assert!(AppConfig::parse(&with_typo, Path::new("config.toml")).is_err());
    }
}
