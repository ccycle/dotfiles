use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::process::{Command, Stdio};

use base64::Engine;
pub use herdr_pr_state::{herdr_bin, run_cmd, which};

use crate::url_norm::file_uri_to_path;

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
    let is_ssh = env::var("SSH_CONNECTION")
        .ok()
        .is_some_and(|v| !v.is_empty());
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
    let is_ssh = env::var("SSH_CONNECTION")
        .ok()
        .is_some_and(|v| !v.is_empty());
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
