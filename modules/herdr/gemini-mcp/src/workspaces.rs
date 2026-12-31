use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::Context;
use serde::Deserialize;

use crate::tools::{VerifyProfile, WorkspaceConfig};

const SUPPORTED_VERSION: u32 = 1;

#[derive(Clone, Debug)]
pub struct WorkspacesFile {
    pub path: PathBuf,
    pub home: PathBuf,
    pub denied_paths: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFormat {
    version: u32,
    workspace: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    path: PathBuf,
    verify: VerifyProfile,
}

impl WorkspacesFile {
    pub fn load(&self) -> anyhow::Result<HashMap<String, WorkspaceConfig>> {
        self.load_unlabeled()
            .with_context(|| format!("workspaces file {}", self.path.display()))
    }

    fn load_unlabeled(&self) -> anyhow::Result<HashMap<String, WorkspaceConfig>> {
        let mode = std::fs::metadata(&self.path)?.permissions().mode();
        anyhow::ensure!(
            mode & 0o022 == 0,
            "is group- or world-writable (mode {:o}); chmod 600 it",
            mode & 0o777
        );
        let parsed: FileFormat = toml::from_str(&std::fs::read_to_string(&self.path)?)?;
        anyhow::ensure!(
            parsed.version == SUPPORTED_VERSION,
            "unsupported version {} (expected {SUPPORTED_VERSION})",
            parsed.version
        );
        anyhow::ensure!(!parsed.workspace.is_empty(), "lists no [[workspace]]");

        let protected = self.protected_paths()?;
        let mut out = HashMap::new();
        for entry in parsed.workspace {
            let root = self
                .checked_root(&entry.path, &protected)
                .with_context(|| format!("workspace {}", entry.name))?;
            let config = WorkspaceConfig {
                root,
                verify_profile: entry.verify,
            };
            anyhow::ensure!(
                out.insert(entry.name.clone(), config).is_none(),
                "duplicate workspace name: {}",
                entry.name
            );
        }
        Ok(out)
    }

    fn protected_paths(&self) -> anyhow::Result<Vec<PathBuf>> {
        let config_dir = self
            .path
            .parent()
            .context("has no parent directory")?
            .canonicalize()?;
        Ok(std::iter::once(config_dir)
            .chain(self.denied_paths.iter().cloned())
            .collect())
    }

    fn checked_root(&self, path: &Path, protected: &[PathBuf]) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(
            path.is_absolute(),
            "path must be absolute: {}",
            path.display()
        );
        let root = path
            .canonicalize()
            .with_context(|| format!("cannot resolve {}", path.display()))?;
        anyhow::ensure!(
            root.join(".git").exists(),
            "{} is not a git checkout (no .git)",
            root.display()
        );
        let home = self
            .home
            .canonicalize()
            .unwrap_or_else(|_| self.home.clone());
        anyhow::ensure!(
            root != home && root != Path::new("/"),
            "{} is $HOME or /",
            root.display()
        );
        if let Some(hit) = protected
            .iter()
            .find(|p| p.starts_with(&root) || root.starts_with(p))
        {
            anyhow::bail!(
                "{} overlaps protected path {}: apply_patch_and_verify writes outside the shell sandbox",
                root.display(),
                hit.display()
            );
        }
        Ok(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        base: PathBuf,
        file: WorkspacesFile,
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn fx(tag: &str) -> Fx {
        let base = std::env::temp_dir().join(format!("herdr-ws-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let base = base.canonicalize().unwrap();
        let cfg_dir = base.join("cfg");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::create_dir_all(base.join("repo/.git")).unwrap();
        std::fs::create_dir_all(base.join("home/.git")).unwrap();
        Fx {
            file: WorkspacesFile {
                path: cfg_dir.join("workspaces.toml"),
                home: base.join("home"),
                denied_paths: vec![base.join("secret")],
            },
            base,
        }
    }

    fn write(fx: &Fx, body: &str, mode: u32) {
        std::fs::write(&fx.file.path, body).unwrap();
        std::fs::set_permissions(&fx.file.path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn entry(name: &str, path: &Path) -> String {
        format!(
            "[[workspace]]\nname = \"{name}\"\npath = \"{}\"\nverify = \"cargo\"\n",
            path.display()
        )
    }

    fn err(fx: &Fx) -> String {
        format!("{:#}", fx.file.load().unwrap_err())
    }

    #[test]
    fn loads_valid_file() {
        let fx = fx("valid");
        write(
            &fx,
            &format!("version = 1\n{}", entry("demo", &fx.base.join("repo"))),
            0o600,
        );
        let map = fx.file.load().unwrap();
        assert_eq!(map["demo"].root, fx.base.join("repo"));
        assert_eq!(map["demo"].verify_profile, VerifyProfile::Cargo);
    }

    #[test]
    fn rejects_group_or_world_writable_file() {
        let fx = fx("mode");
        let body = format!("version = 1\n{}", entry("demo", &fx.base.join("repo")));
        for mode in [0o620, 0o602] {
            write(&fx, &body, mode);
            let e = err(&fx);
            assert!(
                e.contains("writable") && e.contains("workspaces.toml"),
                "{e}"
            );
        }
    }

    #[test]
    fn rejects_non_git_path() {
        let fx = fx("nogit");
        std::fs::create_dir_all(fx.base.join("plain")).unwrap();
        write(
            &fx,
            &format!("version = 1\n{}", entry("demo", &fx.base.join("plain"))),
            0o600,
        );
        assert!(err(&fx).contains("not a git checkout"), "{}", err(&fx));
    }

    #[test]
    fn rejects_root_containing_config_dir() {
        let fx = fx("ancestor");
        std::fs::create_dir_all(fx.base.join(".git")).unwrap();
        write(
            &fx,
            &format!("version = 1\n{}", entry("demo", &fx.base)),
            0o600,
        );
        assert!(err(&fx).contains("overlaps protected path"), "{}", err(&fx));
    }

    #[test]
    fn rejects_root_containing_denied_path() {
        let fx = fx("denied");
        let file = WorkspacesFile {
            denied_paths: vec![fx.base.join("repo/.ssh")],
            ..fx.file.clone()
        };
        write(
            &fx,
            &format!("version = 1\n{}", entry("demo", &fx.base.join("repo"))),
            0o600,
        );
        let e = format!("{:#}", file.load().unwrap_err());
        assert!(e.contains("overlaps protected path"), "{e}");
    }

    #[test]
    fn rejects_home() {
        let fx = fx("home");
        write(
            &fx,
            &format!("version = 1\n{}", entry("demo", &fx.base.join("home"))),
            0o600,
        );
        assert!(err(&fx).contains("is $HOME or /"), "{}", err(&fx));
    }

    #[test]
    fn rejects_malformed_files() {
        let fx = fx("malformed");
        let repo = fx.base.join("repo");
        let cases = [
            ("version = 1\n[[workspace]\n".to_string(), "TOML"),
            (
                format!("version = 2\n{}", entry("demo", &repo)),
                "unsupported version",
            ),
            (
                format!(
                    "version = 1\n{}{}",
                    entry("demo", &repo),
                    entry("demo", &repo)
                ),
                "duplicate",
            ),
            (
                format!("version = 1\n{}extra = 1\n", entry("demo", &repo)),
                "unknown field",
            ),
            (
                "version = 1\n[[workspace]]\nname = \"demo\"\npath = \"/tmp\"\n".to_string(),
                "verify",
            ),
            (
                "version = 1\nworkspace = []\n".to_string(),
                "no [[workspace]]",
            ),
        ];
        for (body, want) in cases {
            write(&fx, &body, 0o600);
            let e = err(&fx);
            assert!(
                e.contains(want) && e.contains("workspaces.toml"),
                "{want}: {e}"
            );
        }
    }
}
