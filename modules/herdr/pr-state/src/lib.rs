use std::collections::BTreeMap;
use std::env;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrState {
    Draft,
    Open,
    Merged,
    Closed,
}

impl PrState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Merged | Self::Closed)
    }
}

impl FromStr for PrState {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "draft" => Ok(Self::Draft),
            "open" => Ok(Self::Open),
            "merged" => Ok(Self::Merged),
            "closed" => Ok(Self::Closed),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Approved,
    ChangesRequested,
    Pending,
    NotRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeability {
    Mergeable,
    Conflicts,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ci {
    Passing,
    Failing,
    Running,
    NoChecks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrStatus {
    pub review: Review,
    pub mergeability: Mergeability,
    pub ci: Ci,
    pub awaiting_reply: bool,
}

impl PrStatus {
    pub fn labels(&self) -> Vec<&'static str> {
        let mut out = vec![match self.review {
            Review::Approved => "approved",
            Review::ChangesRequested => "changes requested",
            Review::Pending => "review pending",
            Review::NotRequired => "no review required",
        }];
        out.push(match self.ci {
            Ci::Passing => "CI passing",
            Ci::Failing => "CI failing",
            Ci::Running => "CI running",
            Ci::NoChecks => "no CI",
        });
        match self.mergeability {
            Mergeability::Mergeable => out.push("mergeable"),
            Mergeability::Conflicts => out.push("conflicts"),
            Mergeability::Unknown => {}
        }
        if self.awaiting_reply {
            out.push("new comments");
        }
        out
    }
}

pub fn herdr_bin() -> String {
    env::var("HERDR_BIN_PATH")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "herdr".to_string())
}

#[derive(Debug)]
pub struct CmdResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    #[allow(dead_code)]
    pub stderr: String,
}

impl CmdResult {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

fn is_executable(path: &Path) -> bool {
    path.metadata()
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

pub fn which(bin: &str) -> Option<PathBuf> {
    if bin.contains('/') {
        let p = PathBuf::from(bin);
        return is_executable(&p).then_some(p);
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn curl_bin() -> String {
    let mac_curl = Path::new("/usr/bin/curl");
    if is_executable(mac_curl) {
        return "/usr/bin/curl".to_string();
    }
    which("curl")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "curl".to_string())
}

pub type EnvDiff = Vec<(String, Option<String>)>;

pub fn direnv_env(dir: &Path) -> EnvDiff {
    if which("direnv").is_none() {
        return Vec::new();
    }
    let Some(res) = run_cmd("direnv", &["export", "json"], Some(dir), 5) else {
        return Vec::new();
    };
    if !res.success() || res.stdout.trim().is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<std::collections::BTreeMap<String, Option<String>>>(&res.stdout)
        .map(|m| m.into_iter().collect())
        .unwrap_or_default()
}

pub fn run_cmd(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout_secs: u64,
) -> Option<CmdResult> {
    run_cmd_with_env(program, args, cwd, &[], timeout_secs)
}

pub fn run_cmd_with_env(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    env_diff: &[(String, Option<String>)],
    timeout_secs: u64,
) -> Option<CmdResult> {
    let mut cmd = Command::new(program);
    for (key, value) in env_diff {
        match value {
            Some(v) => cmd.env(key, v),
            None => cmd.env_remove(key),
        };
    }
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().ok()?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();

    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = out_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = err_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    let status = status?;
    Some(CmdResult {
        exit_code: status.code(),
        stdout,
        stderr,
    })
}

pub fn pr_state_from_gh(item: &Value) -> Option<PrState> {
    let state = item
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if state == "open" && item.get("isDraft").and_then(Value::as_bool).unwrap_or(false) {
        return Some(PrState::Draft);
    }
    PrState::from_str(&state).ok()
}

pub fn pr_state_from_forgejo(item: &Value) -> Option<PrState> {
    if item.get("merged").and_then(Value::as_bool).unwrap_or(false) {
        return Some(PrState::Merged);
    }
    let state_raw = item.get("state").and_then(Value::as_str).unwrap_or("");
    if state_raw == "open" && item.get("draft").and_then(Value::as_bool).unwrap_or(false) {
        return Some(PrState::Draft);
    }
    PrState::from_str(&state_raw.to_lowercase()).ok()
}

pub type PrLookup = (PrState, Option<PrStatus>);

fn login(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|u| u.get("login"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn parse_time(v: &Value, key: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(v.get(key)?.as_str()?).ok()
}

fn last_speaker_is_not<'a>(
    author: &str,
    activity: impl Iterator<Item = (String, Option<chrono::DateTime<chrono::FixedOffset>>)> + 'a,
) -> bool {
    activity
        .filter_map(|(who, at)| Some((at?, who)))
        .max_by_key(|(at, _)| *at)
        .is_some_and(|(_, who)| who != author)
}

pub fn pr_status_from_gh(item: &Value) -> PrStatus {
    let s = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("");
    let review = match s("reviewDecision") {
        "APPROVED" => Review::Approved,
        "CHANGES_REQUESTED" => Review::ChangesRequested,
        "REVIEW_REQUIRED" => Review::Pending,
        _ => Review::NotRequired,
    };
    let mergeability = match s("mergeable") {
        "MERGEABLE" => Mergeability::Mergeable,
        "CONFLICTING" => Mergeability::Conflicts,
        _ => Mergeability::Unknown,
    };
    let checks = item.get("statusCheckRollup").and_then(Value::as_array);
    let (mut failing, mut running) = (false, false);
    for c in checks.into_iter().flatten() {
        let f = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
        match (f("status"), f("conclusion"), f("state")) {
            (
                _,
                "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE",
                _,
            )
            | (_, _, "FAILURE" | "ERROR") => failing = true,
            (_, _, "PENDING" | "EXPECTED") => running = true,
            (st, _, "") if !st.is_empty() && st != "COMPLETED" => running = true,
            _ => {}
        }
    }
    let ci = if failing {
        Ci::Failing
    } else if running {
        Ci::Running
    } else if checks.is_some_and(|c| !c.is_empty()) {
        Ci::Passing
    } else {
        Ci::NoChecks
    };
    let author = login(item, "author");
    let list = |k: &str| {
        item.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let comments = list("comments")
        .into_iter()
        .map(|c| (login(&c, "author"), parse_time(&c, "createdAt")));
    let reviews = list("latestReviews")
        .into_iter()
        .filter(|r| r.get("state").and_then(Value::as_str) == Some("COMMENTED"))
        .map(|r| (login(&r, "author"), parse_time(&r, "submittedAt")));
    PrStatus {
        review,
        mergeability,
        ci,
        awaiting_reply: last_speaker_is_not(&author, comments.chain(reviews)),
    }
}

pub fn pr_status_from_forgejo(
    pr: &Value,
    reviews: &[Value],
    comments: &[Value],
    combined_status: &Value,
) -> PrStatus {
    let mut decisions: BTreeMap<String, &str> = BTreeMap::new();
    for r in reviews {
        if r.get("dismissed").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let state = r.get("state").and_then(Value::as_str).unwrap_or("");
        if matches!(state, "APPROVED" | "REQUEST_CHANGES") {
            decisions.insert(login(r, "user"), state);
        }
    }
    let requested = pr
        .get("requested_reviewers")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    let review = if decisions.values().any(|&d| d == "REQUEST_CHANGES") {
        Review::ChangesRequested
    } else if decisions.values().any(|&d| d == "APPROVED") {
        Review::Approved
    } else if requested {
        Review::Pending
    } else {
        Review::NotRequired
    };
    let draft = pr.get("draft").and_then(Value::as_bool).unwrap_or(false);
    let mergeability = match pr.get("mergeable").and_then(Value::as_bool) {
        _ if draft => Mergeability::Unknown,
        Some(true) => Mergeability::Mergeable,
        Some(false) => Mergeability::Conflicts,
        None => Mergeability::Unknown,
    };
    let total = combined_status
        .get("total_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let ci = match combined_status
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("")
    {
        _ if total == 0 => Ci::NoChecks,
        "success" => Ci::Passing,
        "pending" => Ci::Running,
        "failure" | "error" => Ci::Failing,
        _ => Ci::NoChecks,
    };
    let author = login(pr, "user");
    let activity = comments
        .iter()
        .map(|c| (login(c, "user"), parse_time(c, "created_at")))
        .chain(
            reviews
                .iter()
                .filter(|r| r.get("state").and_then(Value::as_str) == Some("COMMENT"))
                .map(|r| (login(r, "user"), parse_time(r, "submitted_at"))),
        );
    PrStatus {
        review,
        mergeability,
        ci,
        awaiting_reply: last_speaker_is_not(&author, activity),
    }
}

fn curl_json(url: &str) -> Option<Value> {
    let res = run_cmd(&curl_bin(), &["-fsS", "--max-time", "3", url], None, 4)?;
    if !res.success() {
        return None;
    }
    serde_json::from_str(&res.stdout).ok()
}

pub fn find_pr_by_branch(
    repo: &Path,
    branch: &str,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Result<Option<String>, String> {
    let git = |args: &[&str]| {
        run_cmd("git", args, Some(repo), 5)
            .filter(CmdResult::success)
            .map(|r| r.stdout)
            .ok_or(format!("git {} failed in {}", args.join(" "), repo.display()))
    };
    let remote_re = Regex::new(r"^(?:\w+://)?(?:[^@/]*@)?([^/:]+)(?::\d+/|[:/])(.+?)(?:\.git)?/?$")
        .expect("valid remote url regex");
    let mut remotes: Vec<String> = git(&["remote"])?.lines().map(String::from).collect();
    remotes.sort_by_key(|name| name != "origin");
    for name in remotes {
        let url = git(&["remote", "get-url", &name])?;
        let Some(caps) = remote_re.captures(url.trim()) else {
            continue;
        };
        let (host, slug) = (&caps[1], &caps[2]);
        let Some(forge) = forges.get(&host.to_lowercase()) else {
            continue;
        };
        let failed = format!("cannot list the pull requests of {host}/{slug}");
        let found = match forge.cli {
            ForgeCli::Gh => {
                let repo_arg = format!("{host}/{slug}");
                let args = [
                    "pr", "list", "--repo", &repo_arg, "--head", branch, "--state", "all",
                    "--json", "url",
                ];
                let res = run_cmd_with_env("gh", &args, Some(repo), &direnv_env(repo), 4)
                    .filter(CmdResult::success)
                    .ok_or(failed.clone())?;
                let list: Value = serde_json::from_str(&res.stdout).map_err(|_| failed)?;
                list[0]["url"].as_str().map(String::from)
            }
            ForgeCli::Fj => {
                let query = branch.replace('%', "%25").replace('#', "%23").replace('&', "%26").replace('+', "%2B");
                let list = curl_json(&format!(
                    "https://{host}/api/v1/repos/{slug}/pulls?state=all&limit=50&head={query}"
                ))
                .ok_or(failed)?;
                list.as_array()
                    .into_iter()
                    .flatten()
                    .find(|pr| pr["head"]["label"] == branch)
                    .and_then(|pr| pr["html_url"].as_str().map(String::from))
            }
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

pub fn lookup_pr_state(
    url: &str,
    workspace_dir: Option<&Path>,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Option<PrLookup> {
    static HOST_PATH_RE: OnceLock<Regex> = OnceLock::new();
    let host_path_re = HOST_PATH_RE.get_or_init(|| {
        Regex::new(r"^https://([^/]+)(/[^?#]*)").expect("valid host path regex")
    });
    let caps = host_path_re.captures(url)?;
    let host = caps[1].to_lowercase();
    let path = &caps[2];
    let forge = forges.get(&host)?;

    match forge.cli {
        ForgeCli::Gh => {
            static GH_PATH_RE: OnceLock<Regex> = OnceLock::new();
            let gh_re = GH_PATH_RE.get_or_init(|| {
                Regex::new(r"^/([^/]+/[^/]+)/pull/(\d+)").expect("valid gh path regex")
            });
            let path_caps = gh_re.captures(path)?;
            if which("gh").is_none() {
                return None;
            }
            let pr_url = format!("https://{}/{}/pull/{}", &caps[1], &path_caps[1], &path_caps[2]);
            let workspace_dir = workspace_dir.filter(|d| d.is_dir());
            let env_diff = workspace_dir.map(direnv_env).unwrap_or_default();
            let res = run_cmd_with_env(
                "gh",
                &[
                    "pr",
                    "view",
                    &pr_url,
                    "--json",
                    "state,isDraft,reviewDecision,mergeable,statusCheckRollup,author,comments,latestReviews",
                ],
                workspace_dir,
                &env_diff,
                4,
            )?;
            if res.success() {
                let val: Value = serde_json::from_str(&res.stdout).ok()?;
                let state = pr_state_from_gh(&val)?;
                let status = (!state.is_terminal()).then(|| pr_status_from_gh(&val));
                return Some((state, status));
            }
            None
        }
        ForgeCli::Fj => {
            static FJ_PATH_RE: OnceLock<Regex> = OnceLock::new();
            let fj_re = FJ_PATH_RE.get_or_init(|| {
                Regex::new(r"^/([^/]+)/([^/]+)/pulls/(\d+)").expect("valid fj path regex")
            });
            let path_caps = fj_re.captures(path)?;
            let repo_api = format!(
                "https://{}/api/v1/repos/{}/{}",
                &caps[1], &path_caps[1], &path_caps[2]
            );
            let number = &path_caps[3];
            let pr = curl_json(&format!("{repo_api}/pulls/{number}"))?;
            let state = pr_state_from_forgejo(&pr)?;
            if state.is_terminal() {
                return Some((state, None));
            }
            let sha = pr.get("head").and_then(|h| h.get("sha")).and_then(Value::as_str);
            let (reviews, comments, ci) = thread::scope(|sc| {
                let r = sc.spawn(|| curl_json(&format!("{repo_api}/pulls/{number}/reviews")));
                let c = sc.spawn(|| curl_json(&format!("{repo_api}/issues/{number}/comments")));
                let ci = sha.and_then(|sha| curl_json(&format!("{repo_api}/commits/{sha}/status")));
                (r.join().ok().flatten(), c.join().ok().flatten(), ci)
            });
            let status = match (reviews, comments, ci) {
                (Some(Value::Array(r)), Some(Value::Array(c)), Some(ci)) => {
                    Some(pr_status_from_forgejo(&pr, &r, &c, &ci))
                }
                _ => None,
            };
            Some((state, status))
        }
    }
}
