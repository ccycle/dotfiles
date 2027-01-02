use std::fmt;

#[derive(Debug)]
pub struct Error {
    pub kind: &'static str,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Error { kind, message: message.into() }
    }
    pub fn key(key: &str) -> Self {
        Error::new("KeyError", format!("'{key}'"))
    }
    pub fn value(message: impl Into<String>) -> Self {
        Error::new("ValueError", message)
    }
    pub fn os(error: std::io::Error) -> Self {
        Error::new("OSError", error.to_string())
    }
    pub fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }
    pub fn described(&self) -> String {
        format!("{}: {}", self.kind, self.message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

pub fn python_list_repr(items: &[&str]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| format!("'{item}'")).collect();
    format!("[{}]", quoted.join(", "))
}
