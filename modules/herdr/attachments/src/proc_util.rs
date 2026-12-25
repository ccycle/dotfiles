use std::env;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;

use crate::url_norm::file_uri_to_path;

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

pub fn herdr_bin() -> String {
    env::var("HERDR_BIN_PATH")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "herdr".to_string())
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

pub fn osc52_copy(text: &str) {
    let b64 = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    let seq = format!("\x1b]52;c;{b64}\x07");
    if let Ok(mut tty) = OpenOptions::new().write(true).open("/dev/tty") {
        let _ = tty.write_all(seq.as_bytes());
        let _ = tty.flush();
    } else {
        let mut out = std::io::stdout();
        let _ = out.write_all(seq.as_bytes());
        let _ = out.flush();
    }
}

pub fn copy_url(url: &str) {
    if url.is_empty() {
        return;
    }
    osc52_copy(url);
    let is_ssh = env::var("SSH_CONNECTION").ok().is_some_and(|v| !v.is_empty());
    if !is_ssh
        && which("pbcopy").is_some()
        && let Ok(mut child) = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(url.as_bytes());
        }
        let _ = child.wait();
    }
    let hb = herdr_bin();
    let _ = run_cmd(
        &hb,
        &["notification", "show", "Copied link", "--body", url],
        None,
        2,
    );
}

pub fn open_url(url: &str) {
    if url.is_empty() {
        return;
    }
    let is_ssh = env::var("SSH_CONNECTION").ok().is_some_and(|v| !v.is_empty());
    if !is_ssh && cfg!(target_os = "macos") {
        if let Some(path) = file_uri_to_path(url) {
            let _ = Command::new("open").arg(path).status();
        } else {
            let _ = Command::new("open").arg(url).status();
        }
        return;
    }
    copy_url(url);
}
