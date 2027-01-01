use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context;
use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        CacheScope, CallToolResult, ContentBlock, JsonObject, ListToolsResult,
        PaginatedRequestParams, ProtocolVersion, ResultType, ServerCapabilities, ServerConfig,
        Tool,
    },
    schemars,
    service::RequestContext,
    tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

use crate::workspaces::WorkspacesFile;

const MAX_READ_FILES: usize = 10;
const MAX_FILE_BYTES: usize = 64 * 1024;
const PROTECTED_BRANCHES: [&str; 2] = ["main", "master"];
const MAX_SHELL_OUTPUT_BYTES: usize = 128 * 1024;
const DEFAULT_SHELL_TIMEOUT_SECS: u32 = 60;
const MAX_SHELL_TIMEOUT_SECS: u32 = 300;
const MAX_FJ_ARGS: usize = 32;
const SERVER_ENV_PREFIX: &str = "MCP_";
const SECRET_HOME_PATHS: [&str; 7] = [
    ".ssh",
    ".config/sops",
    ".local/share/rbw",
    "Library/Application Support/rbw",
    ".local/state/herdr-gemini-mcp",
    ".gnupg",
    ".aws",
];
const SECRET_SYSTEM_PATHS: [&str; 1] = ["/run/secrets.d"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerifyProfile {
    Cargo,
    Nix,
    Npm,
    None,
}

#[derive(Clone, Debug)]
pub struct WorkspaceConfig {
    pub root: PathBuf,
    pub verify_profile: VerifyProfile,
}

#[derive(Clone, Debug)]
pub struct ScriptPaths {
    pub dispatch: PathBuf,
    pub signing_ready: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ShellConfig {
    pub enabled: bool,
    pub denied_paths: Vec<PathBuf>,
}

impl ShellConfig {
    pub fn new(enabled: bool, home: &Path, workspaces_file: &Path) -> Self {
        let configured = SECRET_HOME_PATHS
            .iter()
            .map(|rel| home.join(rel))
            .chain(SECRET_SYSTEM_PATHS.iter().map(PathBuf::from))
            .chain(workspaces_file.parent().map(Path::to_path_buf));
        let mut denied_paths = Vec::new();
        for path in configured {
            if let Ok(real) = std::fs::canonicalize(&path)
                && real != path
            {
                denied_paths.push(real);
            }
            denied_paths.push(path);
        }
        Self {
            enabled,
            denied_paths,
        }
    }
}

#[derive(Clone)]
pub struct HerdrTools {
    workspaces: Arc<WorkspacesFile>,
    scripts: Arc<ScriptPaths>,
    shell: Arc<ShellConfig>,
    forgejo_token_file: Arc<PathBuf>,
    tool_router: ToolRouter<Self>,
}

#[derive(Clone, Copy, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Agy,
    Opencode,
    Pi,
    Codex,
}

impl AgentKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Agy => "agy",
            Self::Opencode => "opencode",
            Self::Pi => "pi",
            Self::Codex => "codex",
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct HandoffReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(
        description = "Herdr target pane or agent name (e.g. w1:p1 or agy). Leave empty to inspect agent list."
    )]
    target: Option<String>,
    #[schemars(description = "Trailing terminal lines to read (default: 150, max: 400)")]
    lines: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ReadFilesReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(description = "Relative file paths within the workspace (max 10)")]
    paths: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SearchCodeReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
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
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(description = "Unified diff patch text")]
    unified_diff: String,
    #[schemars(
        description = "Verification command preset after applying patch (none / check / test)"
    )]
    verify: VerifyCmd,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SaveHandoffReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(description = "Markdown summary to save to .herdr/handoff.md")]
    summary_md: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShellReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(
        description = "zsh script run as `zsh -lc` with the workspace (or worktree) as cwd"
    )]
    script: String,
    #[schemars(description = "Timeout in seconds (default: 60, max: 300)")]
    timeout_secs: Option<u32>,
}

const WORKTREE_DESC: &str =
    "Optional branch of a linked git worktree of the workspace; omit to use the main checkout";

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchWorktreeReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "New branch to create a worktree on (exclusive with `into`)")]
    name: Option<String>,
    #[schemars(
        description = "Existing worktree branch whose idle agent receives the prompt (exclusive with `name`)"
    )]
    into: Option<String>,
    #[schemars(description = "Base git ref for the new worktree (required with `name`)")]
    base: Option<String>,
    #[schemars(description = "Agent kind to start (required with `name`)")]
    kind: Option<AgentKind>,
    #[schemars(description = "Self-contained prompt for the dispatched agent")]
    prompt: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateWorktreeReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = "New branch name")]
    branch: String,
    #[schemars(description = "Base git ref")]
    base: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommitPrReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(
        description = "Branch of the linked worktree to commit and push (never main/master)"
    )]
    worktree: String,
    #[schemars(description = "Commit message for all pending changes")]
    commit_message: String,
    #[schemars(description = "Pull request title")]
    pr_title: String,
    #[schemars(description = "Pull request body (Markdown)")]
    pr_body: String,
    #[schemars(description = "Base branch to merge into")]
    base: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergePrReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(description = "Pull request number to merge")]
    pr_number: u64,
    #[schemars(
        description = "Optional expected head commit SHA (full or prefix); when set, refuses if the PR head moved"
    )]
    head_sha: Option<String>,
    #[schemars(description = "Delete the head branch after merging (default: false)")]
    delete_branch: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FjReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(description = WORKTREE_DESC)]
    worktree: Option<String>,
    #[schemars(
        description = "Arguments passed to `fj` (allow-listed subcommand and its arguments; `-H`/`--host`, `-C`/`--cwd`, `-R`/`--remote`, and `-r`/`--repo` are rejected because the server binds `fj` to the workspace's origin)"
    )]
    args: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RebasePushReq {
    #[schemars(description = "Registered workspace name")]
    workspace: String,
    #[schemars(
        description = "Branch of the linked worktree to rebase and push (never main/master)"
    )]
    worktree: String,
    #[schemars(description = "Base branch on origin to rebase onto (default: main)")]
    base: Option<String>,
    #[schemars(
        description = "Optional commit message; when set and the worktree has uncommitted changes, stages and commits before rebasing"
    )]
    commit_message: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloneReq {
    #[schemars(description = "A clone root exactly as list_workspaces shows it under Clone Roots")]
    root: String,
    #[schemars(
        description = "Repository name under the root's Forgejo owner (letters, digits, '-', '_', '.'; no leading '.' or '-')"
    )]
    repo: String,
}

#[tool_router]
impl HerdrTools {
    pub fn new(
        workspaces: Arc<WorkspacesFile>,
        scripts: Arc<ScriptPaths>,
        shell: Arc<ShellConfig>,
        forgejo_token_file: Arc<PathBuf>,
    ) -> Self {
        Self {
            workspaces,
            scripts,
            shell,
            forgejo_token_file,
            tool_router: Self::tool_router(),
        }
    }

    fn load_workspaces(&self) -> Result<HashMap<String, WorkspaceConfig>, McpError> {
        self.workspaces
            .load()
            .map_err(|e| McpError::internal_error(format!("{e:#}"), None))
    }

    fn resolve_workspace(&self, name: &str) -> Result<WorkspaceConfig, McpError> {
        self.load_workspaces()?.remove(name).ok_or_else(|| {
            McpError::invalid_params(format!("unregistered workspace: {name}"), None)
        })
    }

    async fn resolve_root(
        &self,
        workspace: &str,
        worktree: Option<&str>,
    ) -> Result<(PathBuf, VerifyProfile), McpError> {
        let ws = self.resolve_workspace(workspace)?;
        let root = tokio::fs::canonicalize(&ws.root)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        match worktree {
            None => Ok((root, ws.verify_profile)),
            Some(branch) => Ok((
                resolve_linked_worktree(&root, branch).await?,
                ws.verify_profile,
            )),
        }
    }

    #[tool(description = "List allowed workspaces and current Herdr workspaces/agents")]
    async fn list_workspaces(&self) -> Result<CallToolResult, McpError> {
        let workspaces = self.load_workspaces()?;
        let mut names: Vec<_> = workspaces
            .iter()
            .map(|(name, cfg)| {
                format!(
                    "- {name}: {} (verify={:?})",
                    cfg.root.display(),
                    cfg.verify_profile
                )
            })
            .collect();
        names.sort();

        let cwd = workspaces
            .values()
            .next()
            .map(|cfg| cfg.root.as_path())
            .unwrap_or_else(|| Path::new("/"));
        let herdr_ws = run_cmd(cwd, "herdr", &["workspace", "list"]).await;
        let herdr_agents = run_cmd(cwd, "herdr", &["agent", "list"]).await;

        let roots: Vec<_> = self
            .workspaces
            .roots()
            .map_err(|e| McpError::internal_error(format!("{e:#}"), None))?
            .iter()
            .map(|r| {
                format!(
                    "- {} (https://{}/{})",
                    r.configured.display(),
                    r.host,
                    r.owner
                )
            })
            .collect();

        let text = format!(
            "## Allowed Workspaces\n{}\n\n## Clone Roots\n{}\n\n## Herdr Workspaces\n{}\n\n## Herdr Agents\n{}",
            names.join("\n"),
            roots.join("\n"),
            herdr_ws,
            herdr_agents,
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }

    #[tool(
        description = "Fetch Herdr recent output, git status/diff stat, and .herdr/handoff.md in one call"
    )]
    async fn get_workspace_handoff(
        &self,
        Parameters(req): Parameters<HandoffReq>,
    ) -> Result<CallToolResult, McpError> {
        let (root, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;
        let root = &root;
        let lines = req.lines.unwrap_or(150).min(400).to_string();

        let herdr_section = match req
            .target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(target) => {
                let out = run_cmd(
                    root,
                    "herdr",
                    &[
                        "agent", "read", target, "--source", "recent", "--lines", &lines,
                    ],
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
        let (canonical_root, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;

        let mut out = String::new();
        for rel in req.paths.iter().take(MAX_READ_FILES) {
            let target = canonical_root.join(rel);
            let Ok(canon) = tokio::fs::canonicalize(&target).await else {
                out.push_str(&format!("### {rel}\n(not found)\n\n"));
                continue;
            };
            if !canon.starts_with(&canonical_root) {
                return Err(McpError::invalid_params(
                    format!("path escapes workspace: {rel}"),
                    None,
                ));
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
        let (canonical_root, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;
        let root = canonical_root.clone();

        let search_target = match req
            .subpath
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(rel) => {
                let canon = tokio::fs::canonicalize(canonical_root.join(rel))
                    .await
                    .map_err(|e| {
                        McpError::invalid_params(format!("invalid subpath {rel}: {e}"), None)
                    })?;
                if !canon.starts_with(&canonical_root) {
                    return Err(McpError::invalid_params(
                        format!("subpath escapes workspace: {rel}"),
                        None,
                    ));
                }
                canon
            }
            None => canonical_root,
        };

        let target_str = search_target.to_string_lossy().into_owned();
        let out = run_cmd(
            &root,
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

    #[tool(
        description = "Apply a unified diff patch and run the workspace's allowlisted verification command"
    )]
    async fn apply_patch_and_verify(
        &self,
        Parameters(req): Parameters<ApplyPatchReq>,
    ) -> Result<CallToolResult, McpError> {
        if patch_touches_git_dir(&req.unified_diff) {
            return Err(McpError::invalid_params(
                "patch must not modify .git/",
                None,
            ));
        }
        let (root, verify_profile) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;

        let check_out = run_git_apply(&root, &req.unified_diff, true)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        if !check_out.status.success() {
            let err = String::from_utf8_lossy(&check_out.stderr);
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "git apply --check failed:\n{err}"
            ))]));
        }

        let apply_out = run_git_apply(&root, &req.unified_diff, false)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        if !apply_out.status.success() {
            let err = String::from_utf8_lossy(&apply_out.stderr);
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "git apply failed:\n{err}"
            ))]));
        }

        let verify_result = run_verify(&root, verify_profile, req.verify).await;
        Ok(CallToolResult::success(vec![ContentBlock::text(format!(
            "patch applied\n\n## Verify\n{verify_result}"
        ))]))
    }

    #[tool(description = "Save handoff notes to .herdr/handoff.md for when agy resumes")]
    async fn save_handoff(
        &self,
        Parameters(req): Parameters<SaveHandoffReq>,
    ) -> Result<CallToolResult, McpError> {
        let (root, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;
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

    #[tool(
        description = "Dispatch a prompt to a new herdr worktree agent (`name` + `base` + `kind`) or to the idle agent of an existing worktree (`into`)"
    )]
    async fn dispatch_worktree(
        &self,
        Parameters(req): Parameters<DispatchWorktreeReq>,
    ) -> Result<CallToolResult, McpError> {
        let args = dispatch_args(&req)?;
        let (root, _) = self.resolve_root(&req.workspace, None).await?;
        let prompt_file = PromptFile::write(&req.prompt).map_err(|e| {
            McpError::internal_error(format!("failed writing prompt file: {e}"), None)
        })?;
        let mut cmd = command(&root, &self.scripts.dispatch, &args);
        cmd.arg("--prompt-file")
            .arg(&prompt_file.0)
            .env("HERDR_ENV", "1");
        let out = run_checked(cmd, "dispatch.sh", Duration::from_secs(120)).await;
        drop(prompt_file);
        Ok(CallToolResult::success(vec![ContentBlock::text(out?)]))
    }

    #[tool(
        description = "Create a herdr git worktree on a new branch cut from `base`, without starting an agent"
    )]
    async fn create_worktree(
        &self,
        Parameters(req): Parameters<CreateWorktreeReq>,
    ) -> Result<CallToolResult, McpError> {
        validate_branch_name("branch", &req.branch)?;
        validate_git_ref("base", &req.base)?;
        let (root, _) = self.resolve_root(&req.workspace, None).await?;
        let root_str = root.to_string_lossy().into_owned();
        let args = [
            "worktree",
            "create",
            "--cwd",
            &root_str,
            "--base",
            &req.base,
            "--branch",
            &req.branch,
            "--no-focus",
            "--json",
        ];
        let out = run_checked(
            command(&root, "herdr", args),
            "herdr worktree create",
            Duration::from_secs(60),
        )
        .await?;
        Ok(CallToolResult::success(vec![ContentBlock::text(out)]))
    }

    #[tool(
        description = "Commit all changes in a linked worktree, push it to origin, and open a Forgejo pull request (never merges)"
    )]
    async fn commit_and_create_forgejo_pr(
        &self,
        Parameters(req): Parameters<CommitPrReq>,
    ) -> Result<CallToolResult, McpError> {
        validate_pr_req(&req)?;
        let (path, _) = self
            .resolve_root(&req.workspace, Some(&req.worktree))
            .await?;
        let (main_root, _) = self.resolve_root(&req.workspace, None).await?;
        if path == main_root {
            return Err(McpError::invalid_params(
                "refusing to commit in the main checkout",
                None,
            ));
        }
        let head = run_checked(
            command(&path, "git", ["symbolic-ref", "--short", "HEAD"]),
            "git symbolic-ref",
            Duration::from_secs(10),
        )
        .await?;
        if head.trim() != req.worktree {
            return Err(McpError::invalid_params(
                format!(
                    "worktree is on branch {:?}, not {:?}",
                    head.trim(),
                    req.worktree
                ),
                None,
            ));
        }
        let origin_url = run_checked(
            command(&path, "git", ["config", "--get", "remote.origin.url"]),
            "git config",
            Duration::from_secs(10),
        )
        .await?;
        let (host, repo) = forgejo_host_repo(origin_url.trim()).ok_or_else(|| {
            McpError::invalid_params(
                format!(
                    "origin is not https://<host>/<owner>/<repo>: {}",
                    origin_url.trim()
                ),
                None,
            )
        })?;

        run_checked(
            command(&path, &self.scripts.signing_ready, [] as [&str; 0]),
            "signing-ready.sh",
            Duration::from_secs(30),
        )
        .await?;

        let mut report = String::new();
        let dirty = run_checked(
            command(&path, "git", ["status", "--porcelain"]),
            "git status",
            Duration::from_secs(30),
        )
        .await?;
        if dirty.trim().is_empty() {
            report.push_str("No uncommitted changes; pushing existing commits.\n");
        } else {
            run_checked(
                command(&path, "git", ["add", "-A"]),
                "git add",
                Duration::from_secs(30),
            )
            .await?;
            let message_arg = format!("--message={}", req.commit_message);
            report.push_str(
                &run_checked(
                    command(&path, "git", ["commit", &message_arg]),
                    "git commit",
                    Duration::from_secs(60),
                )
                .await?,
            );
        }
        let mut push = command(&path, "git", ["push", "-u", "origin", "HEAD"]);
        push.env("GIT_TERMINAL_PROMPT", "0");
        report.push_str(&run_checked(push, "git push", Duration::from_secs(120)).await?);

        let body_arg = format!("--body={}", req.pr_body);
        let fj_out = run_checked(
            command(
                &path,
                "fj",
                [
                    "-H",
                    &host,
                    "pr",
                    "create",
                    "--repo",
                    &repo,
                    "--base",
                    &req.base,
                    "--head",
                    &req.worktree,
                    &body_arg,
                    "--",
                    &req.pr_title,
                ],
            ),
            "fj pr create",
            Duration::from_secs(60),
        )
        .await?;
        let Some(number) = created_pr_number(&fj_out) else {
            report.push_str(&fj_out);
            return Ok(CallToolResult::success(vec![ContentBlock::text(report)]));
        };
        let url = format!("https://{host}/{repo}/pulls/{number}");
        let path_str = path.to_string_lossy().into_owned();
        let contents = run_checked(
            command(
                &path,
                "herdr-attachments",
                [
                    "add",
                    &url,
                    "--kind",
                    "pr",
                    "--title",
                    &req.pr_title,
                    "--added-by",
                    "herdr-gemini-mcp",
                    "--cwd",
                    &path_str,
                ],
            ),
            "herdr-attachments add",
            Duration::from_secs(15),
        )
        .await
        .map_or_else(
            |e| format!("herdr-attachments not updated: {}", e.message),
            |_| "recorded in herdr-attachments".into(),
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(format!(
            "Created PR #{number}: {url}\n{contents}\n\n{report}"
        ))]))
    }

    #[tool(
        description = "Merge an open Forgejo pull request using fast-forward-only via the Forgejo API (requires head to be fast-forwardable onto base; rebase first if needed).",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    async fn merge_forgejo_pr(
        &self,
        Parameters(req): Parameters<MergePrReq>,
    ) -> Result<CallToolResult, McpError> {
        validate_merge_pr_req(&req)?;
        let (path, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;
        let origin_url = run_checked(
            command(&path, "git", ["config", "--get", "remote.origin.url"]),
            "git config",
            Duration::from_secs(10),
        )
        .await?;
        let (host, repo) = forgejo_host_repo(origin_url.trim()).ok_or_else(|| {
            McpError::invalid_params(
                format!(
                    "origin is not https://<host>/<owner>/<repo>: {}",
                    origin_url.trim()
                ),
                None,
            )
        })?;
        let token = read_forgejo_token(&self.forgejo_token_file).await?;
        let api_base = format!("https://{host}/api/v1/repos/{repo}");
        let merged = execute_merge_forgejo_pr(&api_base, &req, |method, url, body| {
            let path = path.clone();
            let token = token.clone();
            async move { forgejo_api_request(&path, &token, method, &url, body.as_deref()).await }
        })
        .await?;

        let url = format!("https://{host}/{repo}/pulls/{}", req.pr_number);
        let path_str = path.to_string_lossy().into_owned();
        let sync_note = run_checked(
            command(
                &path,
                "herdr-attachments",
                ["sync", "--force", "--cwd", &path_str],
            ),
            "herdr-attachments sync",
            Duration::from_secs(15),
        )
        .await
        .map_or_else(
            |e| format!("herdr-attachments not synced: {}", e.message),
            |_| "herdr-attachments synced".into(),
        );
        tracing::info!(
            workspace = %req.workspace,
            worktree = ?req.worktree,
            pr_number = req.pr_number,
            host = %host,
            repo = %repo,
            base_ref = %merged.base_ref,
            head_ref = %merged.head_ref,
            head_sha = %merged.head_sha,
            delete_branch = req.delete_branch.unwrap_or(false),
            "merge_forgejo_pr completed"
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(format!(
            "Merged PR #{} ({} -> {}) via fast-forward-only at {}: {url}\n{sync_note}",
            req.pr_number, merged.head_ref, merged.base_ref, merged.head_sha
        ))]))
    }

    #[tool(
        description = "Fetch origin/<base>, rebase a linked worktree onto it (aborting cleanly on conflict), and push with --force-with-lease to update an existing branch/PR (never merges or pushes to main/master)"
    )]
    async fn rebase_and_push_worktree(
        &self,
        Parameters(req): Parameters<RebasePushReq>,
    ) -> Result<CallToolResult, McpError> {
        let base = validate_rebase_req(&req)?;
        let (path, _) = self
            .resolve_root(&req.workspace, Some(&req.worktree))
            .await?;
        let (main_root, _) = self.resolve_root(&req.workspace, None).await?;
        if path == main_root {
            return Err(McpError::invalid_params(
                "refusing to rebase in the main checkout",
                None,
            ));
        }
        let head = run_checked(
            command(&path, "git", ["symbolic-ref", "--short", "HEAD"]),
            "git symbolic-ref",
            Duration::from_secs(10),
        )
        .await?;
        if head.trim() != req.worktree {
            return Err(McpError::invalid_params(
                format!(
                    "worktree is on branch {:?}, not {:?}",
                    head.trim(),
                    req.worktree
                ),
                None,
            ));
        }

        run_checked(
            command(&path, &self.scripts.signing_ready, [] as [&str; 0]),
            "signing-ready.sh",
            Duration::from_secs(30),
        )
        .await?;

        let mut report = String::new();
        let dirty = run_checked(
            command(&path, "git", ["status", "--porcelain"]),
            "git status",
            Duration::from_secs(30),
        )
        .await?;
        if !dirty.trim().is_empty() {
            let Some(msg) = req.commit_message.as_deref() else {
                return Err(McpError::invalid_params(
                    "worktree has uncommitted changes; pass commit_message or clean the worktree before rebasing",
                    None,
                ));
            };
            run_checked(
                command(&path, "git", ["add", "-A"]),
                "git add",
                Duration::from_secs(30),
            )
            .await?;
            let message_arg = format!("--message={msg}");
            report.push_str(
                &run_checked(
                    command(&path, "git", ["commit", &message_arg]),
                    "git commit",
                    Duration::from_secs(60),
                )
                .await?,
            );
        }

        let mut fetch = command(&path, "git", ["fetch", "origin", base]);
        fetch.env("GIT_TERMINAL_PROMPT", "0");
        report.push_str(&run_checked(fetch, "git fetch", Duration::from_secs(120)).await?);

        let target = format!("origin/{base}");
        let rebase_res = run_checked(
            command(&path, "git", ["rebase", &target]),
            "git rebase",
            Duration::from_secs(120),
        )
        .await;
        match rebase_res {
            Ok(out) => report.push_str(&out),
            Err(err) => {
                let conflicts = run_checked(
                    command(&path, "git", ["diff", "--name-only", "--diff-filter=U"]),
                    "git diff",
                    Duration::from_secs(10),
                )
                .await
                .unwrap_or_default();
                let _ = run_checked(
                    command(&path, "git", ["rebase", "--abort"]),
                    "git rebase --abort",
                    Duration::from_secs(30),
                )
                .await;
                let detail = if conflicts.trim().is_empty() {
                    err.message.to_string()
                } else {
                    format!("{}\nconflicting files:\n{}", err.message, conflicts.trim())
                };
                return Err(McpError::internal_error(
                    format!(
                        "git rebase onto {target} failed (aborted and restored worktree): {detail}"
                    ),
                    None,
                ));
            }
        }

        let mut push = command(
            &path,
            "git",
            ["push", "--force-with-lease", "-u", "origin", "HEAD"],
        );
        push.env("GIT_TERMINAL_PROMPT", "0");
        report.push_str(&run_checked(push, "git push", Duration::from_secs(120)).await?);

        let rev = run_checked(
            command(&path, "git", ["rev-parse", "--short", "HEAD"]),
            "git rev-parse",
            Duration::from_secs(10),
        )
        .await?;
        Ok(CallToolResult::success(vec![ContentBlock::text(format!(
            "Rebased {} onto {target} (HEAD {}) and pushed with --force-with-lease.\n\n{report}",
            req.worktree,
            rev.trim()
        ))]))
    }

    #[tool(
        description = "Run a zsh script for investigation or measurement inside a Seatbelt sandbox that denies every file write (except /dev/null) and reads of credential directories. Its process group is killed when the call ends.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn run_readonly_shell(
        &self,
        Parameters(req): Parameters<ShellReq>,
    ) -> Result<CallToolResult, McpError> {
        self.run_sandboxed_shell("run_readonly_shell", ShellMode::ReadOnly, req)
            .await
    }

    #[tool(
        description = "Run a zsh script that may modify files or start temporary processes, inside a Seatbelt sandbox that denies reads of credential directories and writes under /Volumes. Its process group is killed when the call ends. Prefer run_readonly_shell for investigation.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    async fn run_shell(
        &self,
        Parameters(req): Parameters<ShellReq>,
    ) -> Result<CallToolResult, McpError> {
        self.run_sandboxed_shell("run_shell", ShellMode::Mutating, req)
            .await
    }

    #[tool(
        description = "Run an allow-listed read-only `fj` command against the workspace's Forgejo origin (e.g. pr view/search/status, pr review list, issue view/search/templates, repo view/readme, release/tag list/view, actions tasks, whoami, version). Runs outside the shell sandbox so Forgejo credentials work without exposing them to shell scripts.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn run_readonly_fj(
        &self,
        Parameters(req): Parameters<FjReq>,
    ) -> Result<CallToolResult, McpError> {
        self.run_fj_command("run_readonly_fj", FjMode::ReadOnly, req)
            .await
    }

    #[tool(
        description = "Run an allow-listed mutating `fj` command against the workspace's Forgejo origin (pr edit/comment/assign/unassign/close, issue create/edit/comment/assign/unassign/close, repo create). Never merges PRs or deletes repositories. Runs outside the shell sandbox so Forgejo credentials work without exposing them to shell scripts.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    async fn run_fj(&self, Parameters(req): Parameters<FjReq>) -> Result<CallToolResult, McpError> {
        self.run_fj_command("run_fj", FjMode::Mutating, req).await
    }

    #[tool(
        description = "Clone https://<host>/<owner>/<repo>.git from a clone root's own Forgejo owner into <root>/<repo>, which then appears as a workspace named <repo> (verify=none). Refuses when the target exists.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    async fn clone_repository(
        &self,
        Parameters(req): Parameters<CloneReq>,
    ) -> Result<CallToolResult, McpError> {
        let (url, target) = self.clone_plan(&req)?;
        let out = git_clone(&url, &target).await?;
        tracing::info!(url = %url, target = %target.display(), "clone_repository completed");
        Ok(CallToolResult::success(vec![ContentBlock::text(format!(
            "cloned {url} into {} (workspace {})\n{out}",
            target.display(),
            req.repo
        ))]))
    }
}

impl HerdrTools {
    fn clone_plan(&self, req: &CloneReq) -> Result<(String, PathBuf), McpError> {
        validate_repo_name(&req.repo)?;
        let roots = self
            .workspaces
            .roots()
            .map_err(|e| McpError::internal_error(format!("{e:#}"), None))?;
        let root = roots
            .iter()
            .find(|r| r.configured == Path::new(&req.root))
            .ok_or_else(|| {
                McpError::invalid_params(format!("not a configured root: {:?}", req.root), None)
            })?;
        let target = root.path.join(&req.repo);
        if target.symlink_metadata().is_ok() {
            return Err(McpError::invalid_params(
                format!("{} already exists", target.display()),
                None,
            ));
        }
        let url = format!("https://{}/{}/{}.git", root.host, root.owner, req.repo);
        Ok((url, target))
    }
}

fn validate_repo_name(repo: &str) -> Result<(), McpError> {
    let ok = !repo.is_empty()
        && repo.len() <= 100
        && !repo.starts_with(['.', '-'])
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(McpError::invalid_params(
            format!(
                "repo must be one name segment ([A-Za-z0-9._-], no leading '.' or '-'): {repo:?}"
            ),
            None,
        ))
    }
}

async fn git_clone(url: &str, target: &Path) -> Result<String, McpError> {
    let cwd = target
        .parent()
        .ok_or_else(|| McpError::internal_error("clone target has no parent", None))?;
    let args = [
        std::ffi::OsStr::new("clone"),
        std::ffi::OsStr::new("--"),
        std::ffi::OsStr::new(url),
        target.as_os_str(),
    ];
    let mut cmd = command(cwd, "git", args);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    run_checked(cmd, "git clone", Duration::from_secs(300)).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FjMode {
    ReadOnly,
    Mutating,
}

fn validate_fj_args(mode: FjMode, args: &[String]) -> Result<(), McpError> {
    if args.is_empty() {
        return Err(McpError::invalid_params("args must not be empty", None));
    }
    if args.len() > MAX_FJ_ARGS {
        return Err(McpError::invalid_params(
            format!("too many args: max {MAX_FJ_ARGS}"),
            None,
        ));
    }
    let flags_end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    for arg in &args[..flags_end] {
        if matches!(
            arg.as_str(),
            "-H" | "--host" | "-C" | "--cwd" | "-R" | "--remote" | "-r" | "--repo"
        ) || arg.starts_with("-H")
            || arg.starts_with("--host=")
            || arg.starts_with("-C")
            || arg.starts_with("--cwd=")
            || arg.starts_with("-R")
            || arg.starts_with("--remote=")
            || arg.starts_with("-r")
            || arg.starts_with("--repo=")
        {
            return Err(McpError::invalid_params(
                format!(
                    "flag {arg:?} is not allowed: host and repository come from the workspace's origin"
                ),
                None,
            ));
        }
    }
    let sub: Vec<&str> = args[..flags_end].iter().map(String::as_str).collect();
    let allowed = match mode {
        FjMode::ReadOnly => match sub.as_slice() {
            ["whoami" | "version", ..] => true,
            ["pr", "search" | "view" | "status", ..] => true,
            ["pr", "review", rest @ ..] => rest.contains(&"list"),
            ["issue", "search" | "view" | "templates", ..] => true,
            [
                "repo",
                "view" | "readme" | "star-status" | "watch-status",
                ..,
            ] => true,
            ["release", "list" | "view", ..] => true,
            ["tag", "list" | "view", ..] => true,
            ["actions", "tasks", ..] => true,
            _ => false,
        },
        FjMode::Mutating => matches!(
            sub.as_slice(),
            [
                "pr",
                "edit" | "comment" | "assign" | "unassign" | "close",
                ..
            ] | [
                "issue",
                "create" | "edit" | "comment" | "assign" | "unassign" | "close",
                ..
            ] | ["repo", "create", ..]
        ),
    };
    if !allowed {
        return Err(McpError::invalid_params(
            format!("fj subcommand is not allowed for {mode:?}: {args:?}"),
            None,
        ));
    }
    if matches!(sub.as_slice(), ["repo", "create", ..]) {
        for arg in &args[2..flags_end] {
            let is_disallowed_long = matches!(arg.as_str(), "--push" | "--ssh")
                || arg.starts_with("--push=")
                || arg.starts_with("--ssh=");
            let is_disallowed_short = arg.starts_with('-')
                && !arg.starts_with("--")
                && arg[1..]
                    .chars()
                    .take_while(|&ch| ch != 'd')
                    .any(|ch| matches!(ch, 'p' | 'S'));
            if is_disallowed_long || is_disallowed_short {
                return Err(McpError::invalid_params(
                    format!(
                        "flag {arg:?} is not allowed for `repo create`: pushing or adding remotes from the workspace is disabled"
                    ),
                    None,
                ));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
enum ShellMode {
    ReadOnly,
    Mutating,
}

impl HerdrTools {
    async fn run_fj_command(
        &self,
        tool: &'static str,
        mode: FjMode,
        req: FjReq,
    ) -> Result<CallToolResult, McpError> {
        validate_fj_args(mode, &req.args)?;
        let (path, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;
        let origin_url = run_checked(
            command(&path, "git", ["config", "--get", "remote.origin.url"]),
            "git config",
            Duration::from_secs(10),
        )
        .await?;
        let (host, _) = forgejo_host_repo(origin_url.trim()).ok_or_else(|| {
            McpError::invalid_params(
                format!(
                    "origin is not https://<host>/<owner>/<repo>: {}",
                    origin_url.trim()
                ),
                None,
            )
        })?;
        let mut argv: Vec<&str> = Vec::with_capacity(4 + req.args.len());
        argv.extend(["-H", host.as_str(), "--style", "minimal"]);
        argv.extend(req.args.iter().map(String::as_str));
        let started = Instant::now();
        let out = run_checked(command(&path, "fj", argv), tool, Duration::from_secs(60)).await?;
        let elapsed_ms = started.elapsed().as_millis();
        let subcommand: String = req
            .args
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        tracing::info!(
            tool,
            workspace = %req.workspace,
            worktree = ?req.worktree,
            elapsed_ms,
            subcommand = %subcommand,
            "fj completed"
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(out)]))
    }

    async fn run_sandboxed_shell(
        &self,
        tool: &'static str,
        mode: ShellMode,
        req: ShellReq,
    ) -> Result<CallToolResult, McpError> {
        if !self.shell.enabled {
            return Err(McpError::invalid_request(
                format!(
                    "{tool} is disabled on this host: set services.herdrGeminiMcp.enableShellTool = true"
                ),
                None,
            ));
        }
        if req.script.trim().is_empty() {
            return Err(McpError::invalid_params("script must not be empty", None));
        }
        let timeout_secs = req
            .timeout_secs
            .unwrap_or(DEFAULT_SHELL_TIMEOUT_SECS)
            .clamp(1, MAX_SHELL_TIMEOUT_SECS);
        let (root, _) = self
            .resolve_root(&req.workspace, req.worktree.as_deref())
            .await?;
        let profile = seatbelt_profile(mode, &self.shell.denied_paths);
        let started = Instant::now();
        let run = run_in_sandbox(
            &root,
            &profile,
            &req.script,
            Duration::from_secs(timeout_secs.into()),
        )
        .await
        .map_err(|e| McpError::internal_error(format!("{tool} failed to run: {e}"), None))?;
        let elapsed_ms = started.elapsed().as_millis();
        tracing::info!(
            tool,
            workspace = %req.workspace,
            worktree = ?req.worktree,
            exit = %run.status,
            timed_out = run.timed_out,
            elapsed_ms,
            script = %script_summary(&req.script),
            "shell tool call"
        );
        let mut text = format!("{}\nelapsed_ms: {elapsed_ms}\n", run.status);
        if run.timed_out {
            text.push_str(&format!(
                "timed out after {timeout_secs}s; process group killed\n"
            ));
        }
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&run.output));
        if run.total_bytes > run.output.len() {
            text.push_str(&format!(
                "\n...(truncated: {} of {} output bytes shown)",
                run.output.len(),
                run.total_bytes
            ));
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }
}

fn seatbelt_profile(mode: ShellMode, denied_paths: &[PathBuf]) -> String {
    let mut profile = String::from("(version 1)\n(allow default)\n");
    match mode {
        ShellMode::ReadOnly => profile.push_str(
            "(deny file-write*)\n(allow file-write* (literal \"/dev/null\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\"))\n",
        ),
        ShellMode::Mutating => profile.push_str("(deny file-write* (subpath \"/Volumes\"))\n"),
    }
    if !denied_paths.is_empty() {
        profile.push_str("(deny file-read* file-write*");
        for path in denied_paths {
            profile.push_str(&format!(" (subpath {})", seatbelt_string(path)));
        }
        profile.push_str(")\n");
    }
    profile
}

fn seatbelt_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
}

fn script_summary(script: &str) -> String {
    let first = script.trim().lines().next().unwrap_or_default();
    let mut summary: String = first.chars().take(80).collect();
    if summary.len() < script.trim().len() {
        summary.push('…');
    }
    summary
}

struct SandboxRun {
    status: std::process::ExitStatus,
    timed_out: bool,
    output: Vec<u8>,
    total_bytes: usize,
}

async fn run_in_sandbox(
    cwd: &Path,
    profile: &str,
    script: &str,
    timeout: Duration,
) -> std::io::Result<SandboxRun> {
    let (pipe_tx, mut pipe_rx) = tokio::net::unix::pipe::pipe()?;
    let stdout_fd = pipe_tx.into_blocking_fd()?;
    let stderr_fd = stdout_fd.try_clone()?;
    let mut cmd = command(
        cwd,
        "/usr/bin/sandbox-exec",
        ["-p", profile, "/bin/zsh", "-lc", script],
    );
    cmd.stdout(stdout_fd).stderr(stderr_fd).process_group(0);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with(SERVER_ENV_PREFIX) {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd.spawn()?;
    drop(cmd);
    let pgid = child.id();

    let mut output = Vec::new();
    let mut total_bytes = 0;
    let read = tokio::time::timeout(timeout, async {
        let mut buf = [0u8; 8192];
        loop {
            let n = pipe_rx.read(&mut buf).await?;
            if n == 0 {
                return Ok::<_, std::io::Error>(());
            }
            total_bytes += n;
            let room = MAX_SHELL_OUTPUT_BYTES.saturating_sub(output.len());
            output.extend_from_slice(&buf[..n.min(room)]);
        }
    })
    .await;
    if let Some(pgid) = pgid {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{pgid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    let status = child.wait().await?;
    let timed_out = match read {
        Ok(result) => {
            result?;
            false
        }
        Err(_) => true,
    };
    Ok(SandboxRun {
        status,
        timed_out,
        output,
        total_bytes,
    })
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for HerdrTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        rmcp::handler::server::common::reject_cursor(request.as_ref())?;
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools: self.gemini_compatible_tools(),
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(CacheScope::Public),
        })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router
            .get(name)
            .cloned()
            .map(gemini_compatible_tool)
    }
}

impl HerdrTools {
    fn gemini_compatible_tools(&self) -> Vec<Tool> {
        self.tool_router
            .list_all()
            .into_iter()
            .map(gemini_compatible_tool)
            .collect()
    }
}

const MAX_SCHEMA_REF_DEPTH: usize = 8;
const GEMINI_SUPPORTED_FORMATS: [&str; 6] =
    ["int32", "int64", "float", "double", "enum", "date-time"];

fn gemini_compatible_tool(mut tool: Tool) -> Tool {
    tool.input_schema = Arc::new(gemini_compatible_schema(&tool.input_schema));
    tool.output_schema = tool
        .output_schema
        .map(|schema| Arc::new(gemini_compatible_schema(&schema)));
    tool
}

fn gemini_compatible_schema(schema: &JsonObject) -> JsonObject {
    let defs = ["$defs", "definitions"]
        .iter()
        .filter_map(|key| schema.get(*key).and_then(Value::as_object))
        .flatten()
        .map(|(name, def)| (name.clone(), def.clone()))
        .collect::<JsonObject>();
    let mut out = normalize_schema_node(schema.clone(), &defs, 0);
    out.entry("type")
        .or_insert_with(|| Value::String("object".into()));
    out.entry("properties")
        .or_insert_with(|| Value::Object(JsonObject::new()));
    out
}

fn normalize_schema_node(mut node: JsonObject, defs: &JsonObject, depth: usize) -> JsonObject {
    assert!(
        depth <= MAX_SCHEMA_REF_DEPTH,
        "schema $ref nesting exceeds {MAX_SCHEMA_REF_DEPTH}; recursive types cannot be inlined for Gemini"
    );

    if let Some(Value::String(reference)) = node.remove("$ref") {
        let name = reference
            .strip_prefix("#/$defs/")
            .or_else(|| reference.strip_prefix("#/definitions/"))
            .unwrap_or_else(|| panic!("unsupported schema $ref target: {reference}"));
        let target = defs
            .get(name)
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("schema $ref to unknown definition: {reference}"))
            .clone();
        let mut inlined = normalize_schema_node(target, defs, depth + 1);
        inlined.extend(node);
        node = inlined;
    }

    for key in ["$schema", "$defs", "definitions"] {
        node.remove(key);
    }
    if node
        .get("additionalProperties")
        .is_some_and(Value::is_boolean)
    {
        node.remove("additionalProperties");
    }

    if let Some(Value::String(format)) = node.get("format")
        && !GEMINI_SUPPORTED_FORMATS.contains(&format.as_str())
    {
        node.remove("format");
    }

    match node.remove("type") {
        Some(Value::Array(types)) => {
            let mut non_null = types.into_iter().filter(|t| t.as_str() != Some("null"));
            if let (Some(only), None) = (non_null.next(), non_null.next()) {
                node.insert("type".into(), only);
            }
        }
        Some(Value::String(t)) => {
            node.insert("type".into(), Value::String(t));
        }
        _ => {}
    }

    if let Some(Value::Array(values)) = node.get_mut("enum") {
        values.retain(|v| !v.is_null());
    }

    for key in ["properties", "patternProperties"] {
        if let Some(Value::Object(props)) = node.remove(key) {
            let normalized = props
                .into_iter()
                .map(|(name, prop)| (name, normalize_schema_value(prop, defs, depth)))
                .collect();
            node.insert(key.into(), Value::Object(normalized));
        }
    }
    for key in ["items", "additionalProperties", "not"] {
        if let Some(child) = node.remove(key) {
            node.insert(key.into(), normalize_schema_value(child, defs, depth));
        }
    }
    for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        if let Some(Value::Array(variants)) = node.remove(key) {
            let mut variants: Vec<Value> = variants
                .into_iter()
                .map(|variant| normalize_schema_value(variant, defs, depth))
                .filter(|variant| !is_null_schema(variant))
                .collect();
            if variants.len() == 1 && key != "prefixItems" {
                if let Value::Object(only) = variants.remove(0) {
                    for (k, v) in only {
                        node.entry(k).or_insert(v);
                    }
                }
            } else {
                node.insert(key.into(), Value::Array(variants));
            }
        }
    }
    node
}

fn normalize_schema_value(value: Value, defs: &JsonObject, depth: usize) -> Value {
    match value {
        Value::Object(map) => Value::Object(normalize_schema_node(map, defs, depth)),
        other => other,
    }
}

fn is_null_schema(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.get("type").and_then(Value::as_str) == Some("null"))
}

fn validate_branch_name(field: &str, name: &str) -> Result<(), McpError> {
    let mut chars = name.chars();
    let ok = name.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(McpError::invalid_params(
            format!("{field} must match ^[a-z][a-z0-9_-]{{0,31}}$: {name:?}"),
            None,
        ))
    }
}

fn validate_git_ref(field: &str, git_ref: &str) -> Result<(), McpError> {
    let ok = !git_ref.is_empty()
        && git_ref.len() <= 200
        && !git_ref.starts_with(['-', '/', '.'])
        && !git_ref.ends_with(['/', '.'])
        && !git_ref.ends_with(".lock")
        && !git_ref.contains("..")
        && !git_ref.contains("//")
        && !git_ref.contains("/.")
        && git_ref
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
    if ok {
        Ok(())
    } else {
        Err(McpError::invalid_params(
            format!("{field} is not a safe git ref: {git_ref:?}"),
            None,
        ))
    }
}

fn dispatch_args(req: &DispatchWorktreeReq) -> Result<Vec<String>, McpError> {
    if req.prompt.trim().is_empty() {
        return Err(McpError::invalid_params("prompt must not be empty", None));
    }
    match (&req.name, &req.into) {
        (Some(name), None) => {
            validate_branch_name("name", name)?;
            let (Some(base), Some(kind)) = (&req.base, req.kind) else {
                return Err(McpError::invalid_params(
                    "`name` requires `base` and `kind`",
                    None,
                ));
            };
            validate_git_ref("base", base)?;
            Ok(vec![
                "--name".into(),
                name.clone(),
                "--base".into(),
                base.clone(),
                "--kind".into(),
                kind.as_str().into(),
            ])
        }
        (None, Some(into)) => {
            validate_branch_name("into", into)?;
            if req.base.is_some() || req.kind.is_some() {
                return Err(McpError::invalid_params(
                    "`into` cannot be combined with `base` or `kind`",
                    None,
                ));
            }
            Ok(vec!["--into".into(), into.clone()])
        }
        _ => Err(McpError::invalid_params(
            "set exactly one of `name` or `into`",
            None,
        )),
    }
}

fn validate_pr_req(req: &CommitPrReq) -> Result<(), McpError> {
    validate_branch_name("worktree", &req.worktree)?;
    if PROTECTED_BRANCHES.contains(&req.worktree.as_str()) {
        return Err(McpError::invalid_params(
            format!("refusing to commit on {}", req.worktree),
            None,
        ));
    }
    validate_git_ref("base", &req.base)?;
    for (field, value) in [
        ("commit_message", &req.commit_message),
        ("pr_title", &req.pr_title),
        ("pr_body", &req.pr_body),
    ] {
        if value.trim().is_empty() {
            return Err(McpError::invalid_params(
                format!("{field} must not be empty"),
                None,
            ));
        }
    }
    Ok(())
}

fn validate_rebase_req(req: &RebasePushReq) -> Result<&str, McpError> {
    validate_branch_name("worktree", &req.worktree)?;
    if PROTECTED_BRANCHES.contains(&req.worktree.as_str()) {
        return Err(McpError::invalid_params(
            format!("refusing to rebase {}", req.worktree),
            None,
        ));
    }
    let base = req.base.as_deref().unwrap_or("main");
    validate_git_ref("base", base)?;
    if let Some(msg) = req.commit_message.as_deref()
        && msg.trim().is_empty()
    {
        return Err(McpError::invalid_params(
            "commit_message must not be empty",
            None,
        ));
    }
    Ok(base)
}

fn linked_worktree_path(porcelain: &str, branch: &str) -> Option<PathBuf> {
    let want = format!("branch refs/heads/{branch}");
    porcelain.split("\n\n").skip(1).find_map(|block| {
        let mut lines = block.lines();
        let path = lines.next()?.strip_prefix("worktree ")?;
        lines.any(|l| l == want).then(|| PathBuf::from(path))
    })
}

async fn resolve_linked_worktree(root: &Path, branch: &str) -> Result<PathBuf, McpError> {
    validate_branch_name("worktree", branch)?;
    let porcelain = run_checked(
        command(root, "git", ["worktree", "list", "--porcelain"]),
        "git worktree list",
        Duration::from_secs(10),
    )
    .await?;
    let path = linked_worktree_path(&porcelain, branch).ok_or_else(|| {
        McpError::invalid_params(format!("no linked worktree for branch {branch}"), None)
    })?;
    let canon = tokio::fs::canonicalize(&path).await.map_err(|e| {
        McpError::invalid_params(
            format!("worktree path {} is missing: {e}", path.display()),
            None,
        )
    })?;
    if !canon.is_dir() {
        return Err(McpError::invalid_params(
            format!("worktree path is not a directory: {}", canon.display()),
            None,
        ));
    }
    Ok(canon)
}

pub(crate) fn forgejo_host_repo(remote_url: &str) -> Option<(String, String)> {
    let rest = remote_url.strip_prefix("https://")?;
    let mut parts = rest.split('/');
    let (host, owner, repo) = (parts.next()?, parts.next()?, parts.next()?);
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    let segment_ok = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':'));
    (parts.next().is_none() && host_ok && segment_ok(owner) && segment_ok(repo))
        .then(|| (host.to_string(), format!("{owner}/{repo}")))
}

// fj formats messages with fluent-bundle, which wraps placeables in Unicode isolation marks by default: https://docs.rs/fluent-bundle/latest/fluent_bundle/bundle/struct.FluentBundle.html#method.set_use_isolating
const FLUENT_ISOLATES: [char; 2] = ['\u{2068}', '\u{2069}'];

fn created_pr_number(fj_output: &str) -> Option<u64> {
    let rest =
        &fj_output[fj_output.find("created pull request #")? + "created pull request #".len()..];
    let digits: String = rest
        .trim_start_matches(FLUENT_ISOLATES)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

struct PromptFile(PathBuf);

impl PromptFile {
    fn write(prompt: &str) -> std::io::Result<Self> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut bytes = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::rng(), &mut bytes);
        let name: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("herdr-gemini-mcp-prompt-{name}.md"));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let file = Self(path);
        f.write_all(prompt.as_bytes())?;
        Ok(file)
    }
}

impl Drop for PromptFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn command<A: AsRef<std::ffi::OsStr>>(
    cwd: &Path,
    bin: impl AsRef<std::ffi::OsStr>,
    args: impl IntoIterator<Item = A>,
) -> Command {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}

async fn run_checked(mut cmd: Command, label: &str, timeout: Duration) -> Result<String, McpError> {
    let out = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| {
            McpError::internal_error(
                format!("{label} timed out after {}s", timeout.as_secs()),
                None,
            )
        })?
        .map_err(|e| McpError::internal_error(format!("{label} failed to start: {e}"), None))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(McpError::internal_error(
            format!("{label} failed ({}):\n{text}", out.status),
            None,
        ))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct MergedPrInfo {
    head_sha: String,
    head_ref: String,
    base_ref: String,
}

fn validate_merge_pr_req(req: &MergePrReq) -> Result<(), McpError> {
    if req.pr_number == 0 {
        return Err(McpError::invalid_params("pr_number must be >= 1", None));
    }
    if let Some(sha) = &req.head_sha {
        let ok = (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
        if !ok {
            return Err(McpError::invalid_params(
                format!("head_sha must be 7..=40 hex characters: {sha:?}"),
                None,
            ));
        }
    }
    Ok(())
}

async fn read_forgejo_token(path: &Path) -> Result<String, McpError> {
    let raw = tokio::fs::read_to_string(path).await.map_err(|e| {
        McpError::internal_error(
            format!("failed reading forgejo token {}: {e}", path.display()),
            None,
        )
    })?;
    let token = raw.trim_end_matches(&['\r', '\n'][..]).to_string();
    if token.is_empty() {
        return Err(McpError::internal_error(
            format!("forgejo token file {} is empty", path.display()),
            None,
        ));
    }
    if token.contains(['"', '\r', '\n']) {
        return Err(McpError::internal_error(
            "forgejo token contains invalid header characters",
            None,
        ));
    }
    Ok(token)
}

async fn forgejo_api_request(
    cwd: &Path,
    token: &str,
    method: &str,
    url: &str,
    json_body: Option<&str>,
) -> Result<(u16, String), McpError> {
    let mut cmd = Command::new("curl");
    cmd.current_dir(cwd)
        .args(["-sS", "-K", "-", "-w", "\n%{http_code}", "-X", method])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(body) = json_body {
        cmd.args(["-H", "Content-Type: application/json", "--data-raw", body]);
    }
    cmd.arg(url);
    let mut child = cmd
        .spawn()
        .map_err(|e| McpError::internal_error(format!("curl failed to start: {e}"), None))?;
    if let Some(mut stdin) = child.stdin.take() {
        let cfg = format!("header = \"Authorization: token {token}\"\n");
        stdin.write_all(cfg.as_bytes()).await.map_err(|e| {
            McpError::internal_error(format!("failed writing curl auth config: {e}"), None)
        })?;
        drop(stdin);
    }
    let out = tokio::time::timeout(Duration::from_secs(60), child.wait_with_output())
        .await
        .map_err(|_| McpError::internal_error(format!("curl {method} {url} timed out"), None))?
        .map_err(|e| McpError::internal_error(format!("curl {method} {url} failed: {e}"), None))?;
    if !out.status.success() {
        return Err(McpError::internal_error(
            format!(
                "curl {method} {url} failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            None,
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (body, code_str) = stdout.rsplit_once('\n').ok_or_else(|| {
        McpError::internal_error(
            format!("curl {method} {url} produced unexpected output"),
            None,
        )
    })?;
    let status: u16 = code_str.trim().parse().map_err(|e| {
        McpError::internal_error(
            format!("curl {method} {url} returned invalid HTTP status {code_str:?}: {e}"),
            None,
        )
    })?;
    Ok((status, body.to_string()))
}

async fn execute_merge_forgejo_pr<F, Fut>(
    api_base: &str,
    req: &MergePrReq,
    mut call: F,
) -> Result<MergedPrInfo, McpError>
where
    F: FnMut(&'static str, String, Option<String>) -> Fut,
    Fut: std::future::Future<Output = Result<(u16, String), McpError>>,
{
    let pr_url = format!("{api_base}/pulls/{}", req.pr_number);
    let (status, body) = call("GET", pr_url.clone(), None).await?;
    if status != 200 {
        return Err(McpError::internal_error(
            format!(
                "GET PR #{} failed (HTTP {status}): {}",
                req.pr_number,
                body.trim()
            ),
            None,
        ));
    }
    let pr: Value = serde_json::from_str(&body).map_err(|e| {
        McpError::internal_error(format!("invalid PR JSON for #{}: {e}", req.pr_number), None)
    })?;
    if pr.get("merged").and_then(Value::as_bool) == Some(true) {
        return Err(McpError::invalid_params(
            format!("PR #{} is already merged", req.pr_number),
            None,
        ));
    }
    let state = pr.get("state").and_then(Value::as_str).unwrap_or("unknown");
    if state != "open" {
        return Err(McpError::invalid_params(
            format!("PR #{} is not open (state: {state})", req.pr_number),
            None,
        ));
    }
    if pr.get("draft").and_then(Value::as_bool) == Some(true) {
        return Err(McpError::invalid_params(
            format!("PR #{} is a draft", req.pr_number),
            None,
        ));
    }
    let head_sha = pr
        .pointer("/head/sha")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            McpError::internal_error(
                format!("PR #{} response missing head.sha", req.pr_number),
                None,
            )
        })?
        .to_string();
    let head_ref = pr
        .pointer("/head/ref")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let base_ref = pr
        .pointer("/base/ref")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    if let Some(expected) = &req.head_sha
        && !head_sha
            .to_ascii_lowercase()
            .starts_with(&expected.to_ascii_lowercase())
    {
        return Err(McpError::invalid_params(
            format!(
                "PR #{} head SHA is {head_sha}, does not match expected {expected}",
                req.pr_number
            ),
            None,
        ));
    }

    let merge_url = format!("{pr_url}/merge");
    let merge_body = serde_json::json!({
        "Do": "fast-forward-only",
        "head_commit_id": head_sha,
        "delete_branch_after_merge": req.delete_branch.unwrap_or(false),
    })
    .to_string();
    let (merge_status, merge_resp) = call("POST", merge_url, Some(merge_body)).await?;
    if !(200..300).contains(&merge_status) {
        return Err(McpError::internal_error(
            format!(
                "Forgejo rejected fast-forward-only merge of PR #{} (HTTP {merge_status}): {}",
                req.pr_number,
                merge_resp.trim()
            ),
            None,
        ));
    }

    let (verify_status, verify_body) = call("GET", pr_url, None).await?;
    let verified = verify_status == 200
        && serde_json::from_str::<Value>(&verify_body)
            .ok()
            .and_then(|v| v.get("merged").and_then(Value::as_bool))
            == Some(true);
    if !verified {
        return Err(McpError::internal_error(
            format!(
                "Forgejo accepted merge of PR #{} but post-merge check did not confirm merged=true (HTTP {verify_status})",
                req.pr_number
            ),
            None,
        ));
    }
    Ok(MergedPrInfo {
        head_sha,
        head_ref,
        base_ref,
    })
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

async fn run_git_apply(
    root: &Path,
    diff: &str,
    check_only: bool,
) -> anyhow::Result<std::process::Output> {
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
    child
        .wait_with_output()
        .await
        .context("failed waiting on git apply")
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
                &["--no-build", "--skip-script-tests"],
            )
            .await
        }
        (VerifyProfile::Nix, VerifyCmd::Test) => {
            run_cmd(
                root,
                ".agents/skills/verify-change/scripts/check.sh",
                &["--no-build", "--script-tests"],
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
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn patch_rejects_git_metadata_writes() {
        let evil = "--- a/.git/hooks/pre-commit\n+++ b/.git/hooks/pre-commit\n@@ -0,0 +1 @@\n+id\n";
        assert!(patch_touches_git_dir(evil));

        let normal = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-a\n+b\n";
        assert!(!patch_touches_git_dir(normal));
    }

    fn git(cwd: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    struct Fixture {
        base: PathBuf,
        tools: HerdrTools,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn fixture(tag: &str) -> Fixture {
        let base = std::env::temp_dir().join(format!("herdr-tools-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(base.join("secret.txt"), "top-secret").unwrap();
        std::fs::write(repo.join("ok.txt"), "main-checkout").unwrap();
        git(&repo, &["init", "-q", "-b", "trunk"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        git(&repo, &["worktree", "add", "-q", "-b", "feat-a", "../wt"]);
        std::fs::write(base.join("wt/ok.txt"), "linked-worktree").unwrap();

        let home = base.join("home");
        let workspaces_file = home.join(".config/herdr-gemini-mcp/workspaces.toml");
        std::fs::create_dir_all(workspaces_file.parent().unwrap()).unwrap();
        let scripts = ScriptPaths {
            dispatch: "/nonexistent/dispatch.sh".into(),
            signing_ready: "/nonexistent/signing-ready.sh".into(),
        };
        let mut shell = ShellConfig::new(true, &home, &workspaces_file);
        shell
            .denied_paths
            .push(std::fs::canonicalize(&base).unwrap().join("secret.txt"));
        let workspaces = WorkspacesFile {
            path: workspaces_file,
            home,
            denied_paths: shell.denied_paths.clone(),
        };
        let fx = Fixture {
            base,
            tools: HerdrTools::new(
                Arc::new(workspaces),
                Arc::new(scripts),
                Arc::new(shell),
                Arc::new(PathBuf::from("/nonexistent/agent-forgejo-token")),
            ),
        };
        fx.write_workspaces(&[("demo", "repo")]);
        fx
    }

    impl Fixture {
        fn write_workspaces(&self, entries: &[(&str, &str)]) {
            let body: String = entries
                .iter()
                .map(|(name, dir)| {
                    format!(
                        "[[workspace]]\nname = \"{name}\"\npath = \"{}\"\nverify = \"none\"\n",
                        self.base.join(dir).display()
                    )
                })
                .collect();
            self.write_workspaces_raw(&format!("version = 1\n{body}"));
        }

        fn write_workspaces_raw(&self, body: &str) {
            let path = &self.tools.workspaces.path;
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    #[tokio::test]
    async fn workspace_file_edits_apply_without_restart() {
        let fx = fixture("ws-reload");
        let other = |tools: &HerdrTools| {
            let tools = tools.clone();
            async move {
                tools
                    .read_files(Parameters(ReadFilesReq {
                        workspace: "other".into(),
                        worktree: None,
                        paths: vec!["ok.txt".into()],
                    }))
                    .await
            }
        };
        let err = other(&fx.tools).await.unwrap_err();
        assert!(
            err.message.contains("unregistered workspace: other"),
            "{}",
            err.message
        );

        fx.write_workspaces(&[("demo", "repo"), ("other", "wt")]);
        let res = other(&fx.tools).await.unwrap();
        assert!(
            res.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("linked-worktree")
        );

        fx.write_workspaces_raw("version = 1\n[[workspace]\n");
        let err = read(&fx.tools, None, "ok.txt").await.unwrap_err();
        assert!(err.message.contains("workspaces.toml"), "{}", err.message);
    }

    async fn read(
        tools: &HerdrTools,
        worktree: Option<&str>,
        path: &str,
    ) -> Result<String, McpError> {
        tools
            .read_files(Parameters(ReadFilesReq {
                workspace: "demo".into(),
                worktree: worktree.map(Into::into),
                paths: vec![path.into()],
            }))
            .await
            .map(|res| res.content[0].as_text().unwrap().text.clone())
    }

    #[tokio::test]
    async fn read_files_rejects_parent_traversal() {
        let fx = fixture("traversal");
        assert!(
            read(&fx.tools, None, "ok.txt")
                .await
                .unwrap()
                .contains("main-checkout")
        );
        let err = read(&fx.tools, None, "../secret.txt").await.unwrap_err();
        assert!(err.message.contains("escapes workspace"));
    }

    #[tokio::test]
    async fn worktree_param_resolves_only_linked_worktrees() {
        let fx = fixture("worktree");
        assert!(
            read(&fx.tools, Some("feat-a"), "ok.txt")
                .await
                .unwrap()
                .contains("linked-worktree")
        );

        let err = read(&fx.tools, Some("feat-a"), "../secret.txt")
            .await
            .unwrap_err();
        assert!(err.message.contains("escapes workspace"), "{}", err.message);

        for bad in ["../wt", "--evil", "Feat-A", "feat/a", "a b"] {
            let err = read(&fx.tools, Some(bad), "ok.txt").await.unwrap_err();
            assert!(err.message.contains("must match"), "{bad}: {}", err.message);
        }
        for absent in ["trunk", "nope"] {
            let err = read(&fx.tools, Some(absent), "ok.txt").await.unwrap_err();
            assert!(
                err.message.contains("no linked worktree"),
                "{absent}: {}",
                err.message
            );
        }
    }

    #[test]
    fn branch_and_ref_validation() {
        for ok in ["a", "feat-a", "fix_1", &"a".repeat(32)] {
            assert!(validate_branch_name("b", ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "-a",
            "--flag",
            "Feat",
            "1a",
            "a/b",
            "../x",
            "a b",
            &"a".repeat(33),
        ] {
            assert!(validate_branch_name("b", bad).is_err(), "{bad}");
        }
        for ok in ["main", "origin/main", "release/v1.2", "feat-a"] {
            assert!(validate_git_ref("base", ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "-x",
            "--upload-pack=x",
            "a..b",
            "a b",
            "/a",
            "a/",
            ".a",
            "a/.b",
            "x.lock",
            "a;rm",
            "a@{1}",
            "a\tb",
        ] {
            assert!(validate_git_ref("base", bad).is_err(), "{bad}");
        }
    }

    fn dispatch_req(value: serde_json::Value) -> Result<DispatchWorktreeReq, serde_json::Error> {
        let mut obj = serde_json::json!({ "workspace": "demo", "prompt": "do it" });
        obj.as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        serde_json::from_value(obj)
    }

    #[test]
    fn dispatch_args_are_fixed_and_validated() {
        let new =
            dispatch_req(serde_json::json!({ "name": "feat-b", "base": "main", "kind": "claude" }))
                .unwrap();
        assert_eq!(
            dispatch_args(&new).unwrap(),
            ["--name", "feat-b", "--base", "main", "--kind", "claude"]
        );
        let into = dispatch_req(serde_json::json!({ "into": "feat-a" })).unwrap();
        assert_eq!(dispatch_args(&into).unwrap(), ["--into", "feat-a"]);

        for bad in [
            serde_json::json!({}),
            serde_json::json!({ "name": "feat-b", "into": "feat-a", "base": "main", "kind": "pi" }),
            serde_json::json!({ "name": "--model=x", "base": "main", "kind": "pi" }),
            serde_json::json!({ "name": "feat-b", "base": "--upload-pack=x", "kind": "pi" }),
            serde_json::json!({ "name": "feat-b", "base": "../main", "kind": "pi" }),
            serde_json::json!({ "name": "feat-b", "kind": "pi" }),
            serde_json::json!({ "into": "feat-a", "kind": "pi" }),
            serde_json::json!({ "into": "../feat-a" }),
            serde_json::json!({ "into": "feat-a", "prompt": "  " }),
        ] {
            let req = dispatch_req(bad.clone()).unwrap();
            assert!(dispatch_args(&req).is_err(), "{bad}");
        }
        assert!(
            dispatch_req(serde_json::json!({ "into": "feat-a", "extra_args": ["--model", "x"] }))
                .is_err()
        );
        assert!(
            dispatch_req(
                serde_json::json!({ "name": "feat-b", "base": "main", "kind": "sh -c id" })
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn create_worktree_rejects_before_spawning() {
        let fx = fixture("create");
        for (branch, base) in [
            ("--evil", "main"),
            ("feat-c", "-b"),
            ("feat-c", "a..b"),
            ("../x", "main"),
        ] {
            let err = fx
                .tools
                .create_worktree(Parameters(CreateWorktreeReq {
                    workspace: "demo".into(),
                    branch: branch.into(),
                    base: base.into(),
                }))
                .await
                .unwrap_err();
            assert!(
                err.message.contains("must match") || err.message.contains("safe git ref"),
                "{}",
                err.message
            );
        }
    }

    fn pr_req(worktree: &str) -> CommitPrReq {
        CommitPrReq {
            workspace: "demo".into(),
            worktree: worktree.into(),
            commit_message: "feat: x".into(),
            pr_title: "Do x".into(),
            pr_body: "## Summary".into(),
            base: "main".into(),
        }
    }

    #[tokio::test]
    async fn commit_and_create_pr_validation() {
        assert!(validate_pr_req(&pr_req("feat-a")).is_ok());
        for protected in ["main", "master"] {
            assert!(
                validate_pr_req(&pr_req(protected))
                    .unwrap_err()
                    .message
                    .contains("refusing")
            );
        }
        let mut req = pr_req("feat-a");
        req.commit_message = " \n".into();
        assert!(
            validate_pr_req(&req)
                .unwrap_err()
                .message
                .contains("commit_message")
        );
        let mut req = pr_req("feat-a");
        req.pr_body = String::new();
        assert!(
            validate_pr_req(&req)
                .unwrap_err()
                .message
                .contains("pr_body")
        );
        for base in ["--force", "a..b", "main branch"] {
            let mut req = pr_req("feat-a");
            req.base = base.into();
            assert!(
                validate_pr_req(&req)
                    .unwrap_err()
                    .message
                    .contains("safe git ref"),
                "{base}"
            );
        }

        let fx = fixture("pr");
        let err = fx
            .tools
            .commit_and_create_forgejo_pr(Parameters(pr_req("trunk")))
            .await
            .unwrap_err();
        assert!(
            err.message.contains("no linked worktree"),
            "{}",
            err.message
        );
        let repo = fx.base.join("repo");
        git(
            &repo,
            &["remote", "add", "origin", "git@forgejo.example:o/r.git"],
        );
        let err = fx
            .tools
            .commit_and_create_forgejo_pr(Parameters(pr_req("feat-a")))
            .await
            .unwrap_err();
        assert!(err.message.contains("origin is not"), "{}", err.message);

        git(
            &repo,
            &[
                "remote",
                "set-url",
                "origin",
                "https://forgejo.invalid/o/r.git",
            ],
        );
        let err = fx
            .tools
            .commit_and_create_forgejo_pr(Parameters(pr_req("feat-a")))
            .await
            .unwrap_err();
        assert!(err.message.contains("signing-ready.sh"), "{}", err.message);
        let status = std::process::Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(fx.base.join("wt"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "M ok.txt");
    }

    #[tokio::test]
    async fn rebase_and_push_validates_rebases_and_aborts_conflicts() {
        let req = |worktree: &str| RebasePushReq {
            workspace: "demo".into(),
            worktree: worktree.into(),
            base: None,
            commit_message: None,
        };
        assert_eq!(validate_rebase_req(&req("feat-a")).unwrap(), "main");
        for protected in PROTECTED_BRANCHES {
            assert!(
                validate_rebase_req(&req(protected))
                    .unwrap_err()
                    .message
                    .contains("refusing")
            );
        }
        let mut bad_base = req("feat-a");
        bad_base.base = Some("--force".into());
        assert!(
            validate_rebase_req(&bad_base)
                .unwrap_err()
                .message
                .contains("safe git ref")
        );
        let mut empty_msg = req("feat-a");
        empty_msg.commit_message = Some("   ".into());
        assert!(
            validate_rebase_req(&empty_msg)
                .unwrap_err()
                .message
                .contains("commit_message")
        );

        let fx = fixture("rebase");
        let origin = fx.base.join("origin.git");
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "--bare", "-q"]);
        let repo = fx.base.join("repo");
        let wt = fx.base.join("wt");
        for dir in [&repo, &wt] {
            git(dir, &["config", "user.name", "t"]);
            git(dir, &["config", "user.email", "t@example.invalid"]);
            git(dir, &["config", "commit.gpgsign", "false"]);
        }
        git(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(&repo, &["push", "-q", "-u", "origin", "trunk"]);
        git(&wt, &["add", "-A"]);
        git(&wt, &["commit", "-q", "-m", "feat change"]);
        git(&wt, &["push", "-q", "-u", "origin", "feat-a"]);

        let tools = HerdrTools {
            scripts: Arc::new(ScriptPaths {
                dispatch: "/nonexistent/dispatch.sh".into(),
                signing_ready: "/usr/bin/true".into(),
            }),
            ..fx.tools.clone()
        };

        // Dirty worktree is rejected unless commit_message is given.
        std::fs::write(wt.join("extra.txt"), "wip").unwrap();
        let err = tools
            .rebase_and_push_worktree(Parameters(RebasePushReq {
                workspace: "demo".into(),
                worktree: "feat-a".into(),
                base: Some("trunk".into()),
                commit_message: None,
            }))
            .await
            .unwrap_err();
        assert!(
            err.message.contains("uncommitted changes"),
            "{}",
            err.message
        );

        // Advance origin/trunk on a non-conflicting file, then commit + rebase + force-with-lease push.
        std::fs::write(repo.join("trunk-only.txt"), "from-trunk").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "trunk update"]);
        git(&repo, &["push", "-q", "origin", "trunk"]);

        let res = tools
            .rebase_and_push_worktree(Parameters(RebasePushReq {
                workspace: "demo".into(),
                worktree: "feat-a".into(),
                base: Some("trunk".into()),
                commit_message: Some("add extra".into()),
            }))
            .await
            .unwrap();
        let text = res.content[0].as_text().unwrap().text.as_str();
        assert!(text.contains("Rebased feat-a onto origin/trunk"), "{text}");
        assert!(wt.join("trunk-only.txt").exists());
        assert!(wt.join("extra.txt").exists());

        // Conflicting change on origin/trunk must abort rebase and leave worktree on feat-a.
        std::fs::write(repo.join("ok.txt"), "conflicting-trunk-edit").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "conflicting trunk"]);
        git(&repo, &["push", "-q", "origin", "trunk"]);

        let err = tools
            .rebase_and_push_worktree(Parameters(RebasePushReq {
                workspace: "demo".into(),
                worktree: "feat-a".into(),
                base: Some("trunk".into()),
                commit_message: None,
            }))
            .await
            .unwrap_err();
        assert!(
            err.message.contains("aborted and restored"),
            "{}",
            err.message
        );
        assert!(err.message.contains("ok.txt"), "{}", err.message);
        let head = std::process::Command::new("git")
            .args(["symbolic-ref", "--short", "HEAD"])
            .current_dir(&wt)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "feat-a");
    }

    #[tokio::test]
    async fn clone_repository_validates_and_clones_empty_repo() {
        let fx = fixture("clone");
        let root = fx.base.join("forge.example/alice");
        std::fs::create_dir_all(root.join("exists")).unwrap();
        fx.write_workspaces_raw(&format!(
            "version = 1\n[[root]]\npath = \"{}\"\n",
            root.display()
        ));
        let root_str = root.display().to_string();
        let req = |root: &str, repo: &str| CloneReq {
            root: root.into(),
            repo: repo.into(),
        };

        for bad in ["", ".hidden", "-flag", "a/b", "..", "a b", "x\u{0}"] {
            let err = fx.tools.clone_plan(&req(&root_str, bad)).unwrap_err();
            assert!(
                err.message.contains("one name segment"),
                "{bad:?}: {}",
                err.message
            );
        }
        for bad_root in [
            "/nope",
            "forge.example/alice",
            &fx.base.display().to_string(),
        ] {
            let err = fx.tools.clone_plan(&req(bad_root, "new")).unwrap_err();
            assert!(
                err.message.contains("not a configured root"),
                "{}",
                err.message
            );
        }
        let err = fx
            .tools
            .clone_repository(Parameters(req(&root_str, "exists")))
            .await
            .unwrap_err();
        assert!(err.message.contains("already exists"), "{}", err.message);
        assert!(
            serde_json::from_value::<CloneReq>(
                serde_json::json!({"root": root_str, "repo": "x", "url": "https://evil/x"})
            )
            .is_err()
        );

        let (url, target) = fx.tools.clone_plan(&req(&root_str, "empty")).unwrap();
        assert_eq!(url, "https://forge.example/alice/empty.git");
        assert_eq!(target, root.canonicalize().unwrap().join("empty"));

        let bare = fx.base.join("remote/empty.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare"]);
        git_clone(&format!("file://{}", bare.display()), &target)
            .await
            .unwrap();
        git(
            &target,
            &[
                "remote",
                "set-url",
                "origin",
                "https://forge.example/alice/empty.git",
            ],
        );
        let ws = fx.tools.resolve_workspace("empty").unwrap();
        assert_eq!(ws.root, target);
        assert_eq!(ws.verify_profile, VerifyProfile::None);
        let err = fx.tools.clone_plan(&req(&root_str, "empty")).unwrap_err();
        assert!(err.message.contains("already exists"), "{}", err.message);
    }

    #[test]
    fn forgejo_host_repo_mirrors_api_url_sh() {
        assert_eq!(
            forgejo_host_repo("https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles.git"),
            Some((
                "forgejo.mac-mini-m4-pro.internal".into(),
                "ccycle/dotfiles".into()
            ))
        );
        assert_eq!(
            forgejo_host_repo("https://git.example:3000/o/r"),
            Some(("git.example:3000".into(), "o/r".into()))
        );
        for bad in [
            "git@forgejo.example:o/r.git",
            "http://forgejo.example/o/r",
            "https://forgejo.example/o",
            "https://forgejo.example/o/r/extra",
            "https://user@forgejo.example/o/r",
            "https://forgejo.example/../r",
        ] {
            assert_eq!(forgejo_host_repo(bad), None, "{bad}");
        }
        assert_eq!(
            created_pr_number("created pull request #\u{2068}360\u{2069}: \u{2068}Do x\u{2069}\n"),
            Some(360)
        );
        assert_eq!(
            created_pr_number("created pull request #412: Do x\n"),
            Some(412)
        );
        assert_eq!(created_pr_number("error"), None);
    }

    #[test]
    fn prompt_file_is_private_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        let file = PromptFile::write("hello").unwrap();
        let path = file.0.clone();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
        drop(file);
        assert!(!path.exists());
    }

    async fn shell(
        tools: &HerdrTools,
        mode: ShellMode,
        script: &str,
        timeout_secs: Option<u32>,
    ) -> Result<String, McpError> {
        let req = ShellReq {
            workspace: "demo".into(),
            worktree: None,
            script: script.into(),
            timeout_secs,
        };
        let res = match mode {
            ShellMode::ReadOnly => tools.run_readonly_shell(Parameters(req)).await,
            ShellMode::Mutating => tools.run_shell(Parameters(req)).await,
        };
        res.map(|res| res.content[0].as_text().unwrap().text.clone())
    }

    #[tokio::test]
    async fn sandbox_readonly_shell_reads_but_cannot_write() {
        let fx = fixture("ro-shell");
        let out = shell(
            &fx.tools,
            ShellMode::ReadOnly,
            "cat ok.txt; echo x >/dev/null",
            None,
        )
        .await
        .unwrap();
        assert!(out.starts_with("exit status: 0\n"), "{out}");
        assert!(out.contains("main-checkout"), "{out}");

        let out = shell(&fx.tools, ShellMode::ReadOnly, "touch made.txt", None)
            .await
            .unwrap();
        assert!(
            out.contains("made.txt") && out.contains("Operation not permitted"),
            "{out}"
        );
        assert!(!fx.base.join("repo/made.txt").exists());
    }

    #[tokio::test]
    async fn sandbox_shells_deny_secret_paths() {
        let fx = fixture("secret-shell");
        for mode in [ShellMode::ReadOnly, ShellMode::Mutating] {
            let out = shell(&fx.tools, mode, "cat ../secret.txt", None)
                .await
                .unwrap();
            assert!(
                out.contains("secret.txt: Operation not permitted"),
                "{mode:?}: {out}"
            );
            assert!(!out.contains("top-secret"), "{mode:?}: {out}");
        }
        let home = fx.base.join("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let config = ShellConfig::new(true, &home, &home.join(".config/x/workspaces.toml"));
        assert!(config.denied_paths.contains(&home.join(".ssh")));
        assert!(
            config
                .denied_paths
                .contains(&std::fs::canonicalize(home.join(".ssh")).unwrap())
        );
    }

    #[tokio::test]
    async fn sandbox_shells_cannot_touch_workspaces_file() {
        let fx = fixture("ws-file-shell");
        let target = fx.tools.workspaces.path.display().to_string();
        for (mode, script) in [
            (ShellMode::Mutating, format!("echo evil >> '{target}'")),
            (ShellMode::ReadOnly, format!("cat '{target}'")),
        ] {
            let out = shell(&fx.tools, mode, &script, None).await.unwrap();
            assert!(
                out.to_lowercase().contains("operation not permitted")
                    && out.contains("workspaces.toml"),
                "{mode:?}: {out}"
            );
            assert!(!out.starts_with("exit status: 0\n"), "{mode:?}: {out}");
        }
        assert!(
            !std::fs::read_to_string(&fx.tools.workspaces.path)
                .unwrap()
                .contains("evil")
        );
    }

    #[tokio::test]
    async fn sandbox_run_shell_writes_inside_workspace() {
        let fx = fixture("rw-shell");
        let out = shell(&fx.tools, ShellMode::Mutating, "echo made > made.txt", None)
            .await
            .unwrap();
        assert!(out.starts_with("exit status: 0\n"), "{out}");
        assert_eq!(
            std::fs::read_to_string(fx.base.join("repo/made.txt")).unwrap(),
            "made\n"
        );
    }

    #[tokio::test]
    async fn sandbox_shell_times_out_and_truncates() {
        let fx = fixture("limits-shell");
        let started = Instant::now();
        let out = shell(&fx.tools, ShellMode::ReadOnly, "sleep 5 & wait", Some(1))
            .await
            .unwrap();
        assert!(out.contains("timed out after 1s"), "{out}");
        assert!(started.elapsed() < Duration::from_secs(4));

        let out = shell(&fx.tools, ShellMode::ReadOnly, "yes | head -c 200000", None)
            .await
            .unwrap();
        assert!(
            out.contains("truncated: 131072 of 200000"),
            "{}",
            &out[out.len() - 100..]
        );
    }

    #[tokio::test]
    async fn shell_tools_refuse_when_disabled() {
        let fx = fixture("off-shell");
        let tools = HerdrTools {
            shell: Arc::new(ShellConfig {
                enabled: false,
                denied_paths: Vec::new(),
            }),
            ..fx.tools.clone()
        };
        for mode in [ShellMode::ReadOnly, ShellMode::Mutating] {
            let err = shell(&tools, mode, "touch made.txt", None)
                .await
                .unwrap_err();
            assert!(err.message.contains("enableShellTool"), "{}", err.message);
        }
        assert!(!fx.base.join("repo/made.txt").exists());
        assert!(
            serde_json::from_value::<ShellReq>(
                serde_json::json!({ "workspace": "demo", "script": "id", "env": {} })
            )
            .is_err()
        );
    }

    #[test]
    fn seatbelt_profile_escapes_paths() {
        let profile = seatbelt_profile(ShellMode::Mutating, &[PathBuf::from("/a\"b\\c")]);
        assert!(profile.contains(r#"(subpath "/a\"b\\c")"#), "{profile}");
    }

    #[test]
    fn fj_validation_allows_and_blocks_subcommands() {
        let s = |xs: &[&str]| xs.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();

        for ok in [
            &["whoami"][..],
            &["version"],
            &["pr", "view", "600"],
            &["pr", "search", "--state", "open"],
            &["pr", "status", "600"],
            &["pr", "review", "600", "list"],
            &["issue", "view", "12"],
            &["issue", "search"],
            &["issue", "templates"],
            &["repo", "view"],
            &["repo", "readme"],
            &["release", "list"],
            &["tag", "list"],
            &["actions", "tasks"],
        ] {
            assert!(
                validate_fj_args(FjMode::ReadOnly, &s(ok)).is_ok(),
                "expected readonly ok: {ok:?}"
            );
        }

        for ok in [
            &["pr", "edit", "600", "title", "new title"][..],
            &["pr", "edit", "600", "title", "--", "-H not-a-flag"],
            &["pr", "comment", "600", "looks good"],
            &["pr", "assign", "600", "ccycle"],
            &["pr", "unassign", "600", "ccycle"],
            &["pr", "close", "600"],
            &["issue", "create", "bug title"],
            &["issue", "edit", "12", "title", "fixed"],
            &["issue", "comment", "12", "note"],
            &["issue", "close", "12"],
            &["repo", "create", "scheelite"],
            &[
                "repo",
                "create",
                "--private",
                "-d",
                "prototype",
                "scheelite",
            ],
            &["repo", "create", "-P", "-dprototype", "scheelite"],
        ] {
            assert!(
                validate_fj_args(FjMode::Mutating, &s(ok)).is_ok(),
                "expected mutating ok: {ok:?}"
            );
        }

        for bad in [
            &[][..],
            &["pr", "merge", "600"],
            &["pr", "create", "title"],
            &["pr", "checkout", "600"],
            &["pr", "browse", "600"],
            &["repo", "delete", "dotfiles"],
            &["repo", "edit"],
            &["auth", "add-key"],
            &["actions", "secrets", "list"],
            &["actions", "variables", "list"],
            &["actions", "dispatch", "ci"],
            &["release", "delete", "v1"],
            &["tag", "delete", "v1"],
            &["pr", "edit", "600", "-H", "evil.example", "title", "x"],
            &["pr", "edit", "600", "--host=evil.example", "title", "x"],
            &["pr", "edit", "600", "-C", "/tmp", "title", "x"],
            &["pr", "edit", "600", "--cwd=/tmp", "title", "x"],
            &["pr", "edit", "600", "-R", "upstream", "title", "x"],
            &["pr", "edit", "600", "--repo=other/repo", "title", "x"],
            &["pr", "edit", "600", "-rother/repo", "title", "x"],
            &["repo", "create", "-p", "x"],
            &["repo", "create", "--push", "x"],
            &["repo", "create", "-Pp", "x"],
            &["repo", "create", "-S", "x"],
            &["repo", "create", "--ssh=true", "x"],
            &["repo", "create", "-r", "origin", "x"],
            &["repo", "create", "--remote=origin", "x"],
        ] {
            assert!(
                validate_fj_args(FjMode::Mutating, &s(bad)).is_err(),
                "expected mutating err: {bad:?}"
            );
            assert!(
                validate_fj_args(FjMode::ReadOnly, &s(bad)).is_err(),
                "expected readonly err: {bad:?}"
            );
        }

        // Mutating subcommands are rejected in ReadOnly mode, and vice versa
        assert!(
            validate_fj_args(FjMode::ReadOnly, &s(&["pr", "edit", "600", "title", "x"])).is_err()
        );
        assert!(validate_fj_args(FjMode::ReadOnly, &s(&["repo", "create", "x"])).is_err());
        assert!(validate_fj_args(FjMode::ReadOnly, &s(&["pr", "review", "600"])).is_err());
        assert!(validate_fj_args(FjMode::Mutating, &s(&["pr", "view", "600"])).is_err());
    }

    #[tokio::test]
    async fn run_fj_rejects_non_forgejo_origin_and_unknown_fields() {
        let fx = fixture("fj-non-forgejo");
        git(
            &fx.base.join("repo"),
            &["remote", "add", "origin", "git@github.com:o/r.git"],
        );
        let err = fx
            .tools
            .run_readonly_fj(Parameters(FjReq {
                workspace: "demo".into(),
                worktree: None,
                args: vec!["pr".into(), "view".into(), "1".into()],
            }))
            .await
            .unwrap_err();
        assert!(
            err.message.contains("origin is not https://"),
            "{}",
            err.message
        );
        assert!(
            serde_json::from_value::<FjReq>(serde_json::json!({
                "workspace": "demo",
                "args": ["pr", "view", "1"],
                "host": "evil.example"
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn merge_forgejo_pr_validates_inputs_and_enforces_fast_forward_only() {
        assert!(
            validate_merge_pr_req(&MergePrReq {
                workspace: "demo".into(),
                worktree: None,
                pr_number: 0,
                head_sha: None,
                delete_branch: None,
            })
            .is_err()
        );
        assert!(
            validate_merge_pr_req(&MergePrReq {
                workspace: "demo".into(),
                worktree: None,
                pr_number: 1,
                head_sha: Some("not-hex!".into()),
                delete_branch: None,
            })
            .is_err()
        );
        assert!(
            serde_json::from_value::<MergePrReq>(serde_json::json!({
                "workspace": "demo",
                "pr_number": 1,
                "method": "squash"
            }))
            .is_err()
        );

        let req = MergePrReq {
            workspace: "demo".into(),
            worktree: None,
            pr_number: 42,
            head_sha: Some("abcdef1".into()),
            delete_branch: Some(true),
        };
        let err = execute_merge_forgejo_pr(
            "https://forgejo.test/api/v1/repos/o/r",
            &req,
            |_, _, _| async {
                Ok((
                    200,
                    serde_json::json!({
                        "merged": false,
                        "state": "open",
                        "draft": true,
                        "head": {"sha": "abcdef1234567", "ref": "feat"},
                        "base": {"ref": "main"}
                    })
                    .to_string(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert!(err.message.contains("draft"), "{}", err.message);

        let err = execute_merge_forgejo_pr(
            "https://forgejo.test/api/v1/repos/o/r",
            &req,
            |_, _, _| async {
                Ok((
                    200,
                    serde_json::json!({
                        "merged": true,
                        "state": "closed",
                        "draft": false,
                        "head": {"sha": "abcdef1234567", "ref": "feat"},
                        "base": {"ref": "main"}
                    })
                    .to_string(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert!(err.message.contains("already merged"), "{}", err.message);

        let err = execute_merge_forgejo_pr(
            "https://forgejo.test/api/v1/repos/o/r",
            &req,
            |_, _, _| async {
                Ok((
                    200,
                    serde_json::json!({
                        "merged": false,
                        "state": "open",
                        "draft": false,
                        "head": {"sha": "9999999999999", "ref": "feat"},
                        "base": {"ref": "main"}
                    })
                    .to_string(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert!(err.message.contains("does not match"), "{}", err.message);

        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls_ref = calls.clone();
        let info = execute_merge_forgejo_pr(
            "https://forgejo.test/api/v1/repos/o/r",
            &req,
            move |method, url, body| {
                let calls = calls_ref.clone();
                async move {
                    let idx = {
                        let mut g = calls.lock().unwrap();
                        g.push((method.to_string(), url.clone(), body.clone()));
                        g.len()
                    };
                    match idx {
                        1 => Ok((
                            200,
                            serde_json::json!({
                                "merged": false,
                                "state": "open",
                                "draft": false,
                                "head": {"sha": "abcdef1234567890", "ref": "feat-x"},
                                "base": {"ref": "main"}
                            })
                            .to_string(),
                        )),
                        2 => Ok((200, String::new())),
                        3 => Ok((200, serde_json::json!({"merged": true}).to_string())),
                        _ => panic!("unexpected call {idx}"),
                    }
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(
            info,
            MergedPrInfo {
                head_sha: "abcdef1234567890".into(),
                head_ref: "feat-x".into(),
                base_ref: "main".into(),
            }
        );
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[1].0, "POST");
        assert_eq!(
            recorded[1].1,
            "https://forgejo.test/api/v1/repos/o/r/pulls/42/merge"
        );
        let payload: Value = serde_json::from_str(recorded[1].2.as_deref().unwrap()).unwrap();
        assert_eq!(payload["Do"], "fast-forward-only");
        assert_eq!(payload["head_commit_id"], "abcdef1234567890");
        assert_eq!(payload["delete_branch_after_merge"], true);
    }
}
