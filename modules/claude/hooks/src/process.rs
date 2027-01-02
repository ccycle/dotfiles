use crate::error::python_list_repr;
use crate::{Error, Result};
use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct Run<'a> {
    pub args: &'a [&'a str],
    pub cwd: Option<&'a str>,
    pub input: Option<&'a str>,
    pub timeout_seconds: Option<u64>,
}

fn code(status: ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| -status.signal().unwrap_or(0))
}

fn read_all(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

impl Run<'_> {
    pub fn new<'a>(args: &'a [&'a str]) -> Run<'a> {
        Run { args, cwd: None, input: None, timeout_seconds: None }
    }

    pub fn output(&self) -> Result<Output> {
        let mut command = Command::new(self.args[0]);
        command.args(&self.args[1..]).stdout(Stdio::piped()).stderr(Stdio::piped());
        command.stdin(if self.input.is_some() { Stdio::piped() } else { Stdio::null() });
        if let Some(cwd) = self.cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().map_err(Error::os)?;
        let stdout = read_all(child.stdout.take().expect("stdout is piped"));
        let stderr = read_all(child.stderr.take().expect("stderr is piped"));
        if let Some(input) = self.input {
            let mut stdin = child.stdin.take().expect("stdin is piped");
            let _ = stdin.write_all(input.as_bytes());
        }
        let pid = child.id() as libc::pid_t;
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(child.wait());
        });
        let waited = match self.timeout_seconds {
            None => receiver.recv().expect("waiter thread sends once"),
            Some(seconds) => match receiver.recv_timeout(Duration::from_secs(seconds)) {
                Ok(status) => status,
                Err(_) => {
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                    let _ = receiver.recv();
                    return Err(Error::new(
                        "TimeoutExpired",
                        format!("Command '{}' timed out after {seconds} seconds", python_list_repr(self.args)),
                    ));
                }
            },
        };
        let status = waited.map_err(Error::os)?;
        Ok(Output {
            code: code(status),
            stdout: stdout.join().unwrap_or_default(),
            stderr: stderr.join().unwrap_or_default(),
        })
    }
}

pub fn which(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var("PATH").unwrap_or_default().split(':').any(|dir| {
        std::fs::metadata(crate::path::join2(dir, name))
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    })
}
