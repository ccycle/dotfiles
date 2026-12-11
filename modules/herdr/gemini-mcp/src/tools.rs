use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

use anyhow::Context;
use rmcp::{
    ErrorData as McpError, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use tokio::{io::AsyncWriteExt, process::Command};

const MAX_READ_FILES: usize = 10;
const MAX_FILE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyProfile {
    Cargo,
    Nix,
    Npm,
    None,
}

impl VerifyProfile {
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw {
            "cargo" => Ok(Self::Cargo),
            "nix" => Ok(Self::Nix),
            "npm" => Ok(Self::Npm),
            "none" => Ok(Self::None),
            other => anyhow::bail!("unknown verify profile: {other}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorkspaceConfig {
    pub root: PathBuf,
    pub verify_profile: VerifyProfile,
}

#[derive(Clone)]
pub struct HerdrTools {
    workspaces: Arc<HashMap<String, WorkspaceConfig>>,
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct HandoffReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "Herdr target pane or agent name (e.g. w1:p1 or agy). Leave empty to inspect agent list.")]
    target: Option<String>,
    #[schemars(description = "Trailing terminal lines to read (default: 150, max: 400)")]
    lines: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ReadFilesReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "Relative file paths within the workspace (max 10)")]
    paths: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SearchCodeReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "ripgrep pattern to search")]
    pattern: String,
    #[schemars(description = "Optional relative subdirectory or file path")]
    subpath: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerifyCmd {
    None,
    Check,
    Test,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ApplyPatchReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "Unified diff patch text")]
    unified_diff: String,
    #[schemars(description = "Verification command preset after applying patch (none / check / test)")]
    verify: VerifyCmd,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SaveHandoffReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "Markdown summary to save to .herdr/handoff.md")]
    summary_md: String,
}

#[tool_router]
impl HerdrTools {
    pub fn new(workspaces: Arc<HashMap<String, WorkspaceConfig>>) -> Self {
        Self {
            workspaces,
            tool_router: Self::tool_router(),
        }
    }

    fn resolve_workspace(&self, name: &str) -> Result<&WorkspaceConfig, McpError> {
        self.workspaces
            .get(name)
            .ok_or_else(|| McpError::invalid_params(format!("unregistered workspace: {name}"), None))
    }

    #[tool(description = "List allowed workspaces and current Herdr workspaces/agents")]
    async fn list_workspaces(&self) -> Result<CallToolResult, McpError> {
        let mut names: Vec<_> = self
            .workspaces
            .iter()
            .map(|(name, cfg)| format!("- {name}: {} (verify={:?})", cfg.root.display(), cfg.verify_profile))
            .collect();
        names.sort();

        let cwd = self
            .workspaces
            .values()
            .next()
            .map(|cfg| cfg.root.as_path())
            .unwrap_or_else(|| Path::new("/"));
        let herdr_ws = run_cmd(cwd, "herdr", &["workspace", "list"]).await;
        let herdr_agents = run_cmd(cwd, "herdr", &["agent", "list"]).await;

        let text = format!(
            "## Allowed Workspaces\n{}\n\n## Herdr Workspaces\n{}\n\n## Herdr Agents\n{}",
            names.join("\n"),
            herdr_ws,
            herdr_agents,
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }

    #[tool(description = "Fetch Herdr recent output, git status/diff stat, and .herdr/handoff.md in one call")]
    async fn get_workspace_handoff(
        &self,
        Parameters(req): Parameters<HandoffReq>,
    ) -> Result<CallToolResult, McpError> {
        let ws = self.resolve_workspace(&req.workspace)?;
        let root = &ws.root;
        let lines = req.lines.unwrap_or(150).min(400).to_string();

        let herdr_section = match req.target.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(target) => {
                let out = run_cmd(
                    root,
                    "herdr",
                    &["agent", "read", target, "--source", "recent", "--lines", &lines],
                )
                .await;
                format!("## Herdr Output ({target})\n{out}")
            }
            None => {
                let agents = run_cmd(root, "herdr", &["agent", "list"]).await;
                format!("## Herdr Agents\n{agents}")
            }
        };

        let git_status = run_cmd(root, "git", &["status", "--short", "--branch"]).await;
        let git_diff = run_cmd(root, "git", &["diff", "--stat"]).await;
        let handoff_note = tokio::fs::read_to_string(root.join(".herdr/handoff.md"))
            .await
            .unwrap_or_else(|_| "(none)".into());

        let text = format!(
            "{herdr_section}\n\n## Git Status\n{git_status}\n\n## Git Diff Stat\n{git_diff}\n\n## .herdr/handoff.md\n{handoff_note}"
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }

    #[tool(description = "Read up to 10 files inside an allowed workspace")]
    async fn read_files(
        &self,
        Parameters(req): Parameters<ReadFilesReq>,
    ) -> Result<CallToolResult, McpError> {
        let root = &self.resolve_workspace(&req.workspace)?.root;
        let canonical_root = tokio::fs::canonicalize(root)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let mut out = String::new();
        for rel in req.paths.iter().take(MAX_READ_FILES) {
            let target = canonical_root.join(rel);
            let Ok(canon) = tokio::fs::canonicalize(&target).await else {
                out.push_str(&format!("### {rel}\n(not found)\n\n"));
                continue;
            };
            if !canon.starts_with(&canonical_root) {
                return Err(McpError::invalid_params(format!("path escapes workspace: {rel}"), None));
            }
            let body = match tokio::fs::read(&canon).await {
                Ok(bytes) => {
                    let truncated = bytes.len() > MAX_FILE_BYTES;
                    let slice = &bytes[..bytes.len().min(MAX_FILE_BYTES)];
                    let text = String::from_utf8_lossy(slice);
                    if truncated {
                        format!("{text}\n...(truncated at {MAX_FILE_BYTES} bytes)")
                    } else {
                        text.into_owned()
                    }
                }
                Err(e) => format!("(read error: {e})"),
            };
            out.push_str(&format!("### {rel}\n```\n{body}\n```\n\n"));
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(out)]))
    }

    #[tool(description = "Search code with ripgrep inside an allowed workspace")]
    async fn search_code(
        &self,
        Parameters(req): Parameters<SearchCodeReq>,
    ) -> Result<CallToolResult, McpError> {
        let root = &self.resolve_workspace(&req.workspace)?.root;
        let canonical_root = tokio::fs::canonicalize(root)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let search_target = match req.subpath.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(rel) => {
                let canon = tokio::fs::canonicalize(canonical_root.join(rel))
                    .await
                    .map_err(|e| McpError::invalid_params(format!("invalid subpath {rel}: {e}"), None))?;
                if !canon.starts_with(&canonical_root) {
                    return Err(McpError::invalid_params(format!("subpath escapes workspace: {rel}"), None));
                }
                canon
            }
            None => canonical_root,
        };

        let target_str = search_target.to_string_lossy().into_owned();
        let out = run_cmd(
            root,
            "rg",
            &[
                "--line-number",
                "--no-heading",
                "--max-count",
                "50",
                "--",
                &req.pattern,
                &target_str,
            ],
        )
        .await;
        Ok(CallToolResult::success(vec![ContentBlock::text(out)]))
    }

    #[tool(description = "Apply a unified diff patch and run the workspace's allowlisted verification command")]
    async fn apply_patch_and_verify(
        &self,
        Parameters(req): Parameters<ApplyPatchReq>,
    ) -> Result<CallToolResult, McpError> {
        let ws = self.resolve_workspace(&req.workspace)?;
        if patch_touches_git_dir(&req.unified_diff) {
            return Err(McpError::invalid_params("patch must not modify .git/", None));
        }

        let check_out = run_git_apply(&ws.root, &req.unified_diff, true)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        if !check_out.status.success() {
            let err = String::from_utf8_lossy(&check_out.stderr);
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "git apply --check failed:\n{err}"
            ))]));
        }

        let apply_out = run_git_apply(&ws.root, &req.unified_diff, false)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        if !apply_out.status.success() {
            let err = String::from_utf8_lossy(&apply_out.stderr);
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "git apply failed:\n{err}"
            ))]));
        }

        let verify_result = run_verify(&ws.root, ws.verify_profile, req.verify).await;
        Ok(CallToolResult::success(vec![ContentBlock::text(format!(
            "patch applied\n\n## Verify\n{verify_result}"
        ))]))
    }

    #[tool(description = "Save handoff notes to .herdr/handoff.md for when agy resumes")]
    async fn save_handoff(
        &self,
        Parameters(req): Parameters<SaveHandoffReq>,
    ) -> Result<CallToolResult, McpError> {
        let root = &self.resolve_workspace(&req.workspace)?.root;
        let dir = root.join(".herdr");
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        tokio::fs::write(dir.join("handoff.md"), req.summary_md)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(CallToolResult::success(vec![ContentBlock::text(
            "Saved handoff summary to .herdr/handoff.md",
        )]))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for HerdrTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

fn patch_touches_git_dir(diff: &str) -> bool {
    diff.lines().any(|line| {
        if let Some(rest) = line
            .strip_prefix("+++ ")
            .or_else(|| line.strip_prefix("--- "))
        {
            let trimmed = rest.trim();
            let path = trimmed
                .strip_prefix("a/")
                .or_else(|| trimmed.strip_prefix("b/"))
                .unwrap_or(trimmed);
            return path == ".git" || path.starts_with(".git/");
        }
        false
    })
}

async fn run_git_apply(root: &Path, diff: &str, check_only: bool) -> anyhow::Result<std::process::Output> {
    let mut args = vec!["apply", "--whitespace=nowarn"];
    if check_only {
        args.push("--check");
    }
    args.push("-");

    let mut child = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed spawning git apply")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(diff.as_bytes()).await?;
    }
    child.wait_with_output().await.context("failed waiting on git apply")
}

async fn run_verify(root: &Path, profile: VerifyProfile, cmd: VerifyCmd) -> String {
    match (profile, cmd) {
        (_, VerifyCmd::None) => "verification skipped".into(),
        (VerifyProfile::None, _) => "no verification command configured for this workspace".into(),
        (VerifyProfile::Cargo, VerifyCmd::Check) => run_cmd(root, "cargo", &["check"]).await,
        (VerifyProfile::Cargo, VerifyCmd::Test) => run_cmd(root, "cargo", &["test"]).await,
        (VerifyProfile::Nix, VerifyCmd::Check) => {
            run_cmd(
                root,
                ".agents/skills/verify-change/scripts/check.sh",
                &["--skip-script-tests"],
            )
            .await
        }
        (VerifyProfile::Nix, VerifyCmd::Test) => {
            run_cmd(
                root,
                ".agents/skills/verify-change/scripts/check.sh",
                &["--script-tests"],
            )
            .await
        }
        (VerifyProfile::Npm, VerifyCmd::Check) => run_cmd(root, "npm", &["run", "check"]).await,
        (VerifyProfile::Npm, VerifyCmd::Test) => run_cmd(root, "npm", &["test"]).await,
    }
}

async fn run_cmd(cwd: &Path, bin: &str, args: &[&str]) -> String {
    match Command::new(bin).args(args).current_dir(cwd).output().await {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            format!("{stdout}{stderr}")
        }
        Err(e) => format!("command failed ({bin}): {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_rejects_git_metadata_writes() {
        let evil = "--- a/.git/hooks/pre-commit\n+++ b/.git/hooks/pre-commit\n@@ -0,0 +1 @@\n+id\n";
        assert!(patch_touches_git_dir(evil));

        let normal = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-a\n+b\n";
        assert!(!patch_touches_git_dir(normal));
    }

    #[tokio::test]
    async fn read_files_rejects_parent_traversal() {
        let base = std::env::temp_dir().join(format!("herdr-tools-test-{}", std::process::id()));
        let ws_dir = base.join("ws");
        std::fs::create_dir_all(&ws_dir).unwrap();
        std::fs::write(base.join("secret.txt"), "top-secret").unwrap();
        std::fs::write(ws_dir.join("ok.txt"), "hello").unwrap();

        let mut map = HashMap::new();
        map.insert(
            "demo".into(),
            WorkspaceConfig {
                root: ws_dir.clone(),
                verify_profile: VerifyProfile::None,
            },
        );
        let tools = HerdrTools::new(Arc::new(map));

        let ok_res = tools
            .read_files(Parameters(ReadFilesReq {
                workspace: "demo".into(),
                paths: vec!["ok.txt".into()],
            }))
            .await
            .unwrap();
        let ok_text = ok_res.content[0].as_text().unwrap().text.as_str();
        assert!(ok_text.contains("hello"));

        let err = tools
            .read_files(Parameters(ReadFilesReq {
                workspace: "demo".into(),
                paths: vec!["../secret.txt".into()],
            }))
            .await
            .unwrap_err();
        assert!(err.message.contains("escapes workspace"));

        let _ = std::fs::remove_dir_all(base);
    }
}
