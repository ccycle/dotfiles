use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use herdr_pr_state::ForgeConfig;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoordinatorConfig {
    pub target: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanupConfig {
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub forges: BTreeMap<String, ForgeConfig>,
    pub coordinator: Option<CoordinatorConfig>,
    pub cleanup: Option<CleanupConfig>,
}

fn path() -> Result<PathBuf, String> {
    let set = |name| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = set("HERDR_PLUGIN_CONFIG_DIR") {
        return Ok(dir.join("config.toml"));
    }
    let base = match set("XDG_CONFIG_HOME") {
        Some(dir) => dir,
        None => set("HOME")
            .ok_or("neither XDG_CONFIG_HOME nor HOME is set")?
            .join(".config"),
    };
    Ok(base.join("herdr/plugins/config/daglite/config.toml"))
}

pub fn load() -> Result<Config, String> {
    let path = path()?;
    let raw = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&raw).map_err(|e| format!("invalid config {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn forges_match_herdr_attachments() {
        let forges = |raw: &str| toml::from_str::<toml::Table>(raw).unwrap()["forges"].clone();
        assert_eq!(
            forges(include_str!("../config.toml")),
            forges(include_str!("../../attachments/config.toml")),
            "copy [forges] from modules/herdr/attachments/config.toml into modules/herdr/daglite/config.toml"
        );
    }
}
