use crate::path::basename;
use crate::text::{split_whitespace, strip};
use crate::{Error, Result};
use fancy_regex::Regex;
use std::sync::LazyLock;

const EXECUTING_WORDS: [&str; 6] = ["bash", "sh", "zsh", "eval", "source", "."];
static HEREDOC_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?<!<)<<(?!<)-?\s*(['"]?)([A-Za-z_][A-Za-z0-9_]*)\1"#).unwrap());

pub fn without_data_heredocs(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut delimiter: Option<String> = None;
    for line in text.split('\n') {
        if let Some(d) = &delimiter {
            if strip(line) == d {
                delimiter = None;
            }
            continue;
        }
        kept.push(line);
        let start = HEREDOC_START.captures(line).ok().flatten();
        let executes = split_whitespace(line).iter().any(|word| EXECUTING_WORDS.contains(&basename(word)));
        if let Some(start) = start {
            if !executes {
                delimiter = Some(start[2].to_string());
            }
        }
    }
    kept.join("\n")
}

const OPERATOR_CHARS: &str = "|&;()<>\n";

pub enum Token {
    Comment,
    Op(String),
    Word(String),
}

fn index_error() -> Error {
    Error::new("IndexError", "string index out of range")
}

pub fn shell_tokens(text: &str) -> Result<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let at = |j: usize| chars.get(j).copied().ok_or_else(index_error);
    let slice = |i: usize, j: usize| chars[i.min(n)..j.min(n)].iter().collect::<String>();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == ' ' || c == '\t' {
            i += 1;
            continue;
        }
        let mut j = i;
        if c == '#' {
            j = chars[i..].iter().position(|&x| x == '\n').map_or(n, |p| i + p);
            tokens.push(Token::Comment);
        } else if OPERATOR_CHARS.contains(c) {
            while j < n && OPERATOR_CHARS.contains(chars[j]) {
                j += 1;
            }
            tokens.push(Token::Op(slice(i, j)));
        } else {
            while j < n && !OPERATOR_CHARS.contains(chars[j]) && chars[j] != ' ' && chars[j] != '\t' {
                match chars[j] {
                    '\\' => j += 2,
                    '\'' => {
                        let close = chars[j + 1..]
                            .iter()
                            .position(|&x| x == '\'')
                            .ok_or_else(|| Error::value("substring not found"))?;
                        j = j + 1 + close + 1;
                    }
                    '"' => {
                        j += 1;
                        while at(j)? != '"' {
                            j += if at(j)? == '\\' { 2 } else { 1 };
                        }
                        j += 1;
                    }
                    _ => j += 1,
                }
            }
            tokens.push(Token::Word(slice(i, j)));
        }
        i = j;
    }
    Ok(tokens)
}

pub fn commands(tokens: Vec<Token>) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut next_is_redirect_target = false;
    for token in tokens {
        match token {
            Token::Comment => {}
            Token::Op(op) => {
                if op.contains(['<', '>']) {
                    next_is_redirect_target = true;
                } else {
                    commands.push(std::mem::take(&mut words));
                }
            }
            Token::Word(_) if next_is_redirect_target => next_is_redirect_target = false,
            Token::Word(word) => words.push(word),
        }
    }
    commands.push(words);
    commands.into_iter().filter(|c| !c.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_data_heredoc_bodies_but_keeps_executed_ones() {
        assert_eq!(without_data_heredocs("cat <<'EOF'\nsecret\nEOF\nnext"), "cat <<'EOF'\nnext");
        assert_eq!(without_data_heredocs("bash <<EOF\nrun\nEOF"), "bash <<EOF\nrun\nEOF");
        assert_eq!(without_data_heredocs("x <<< y\nz"), "x <<< y\nz");
    }

    #[test]
    fn unterminated_quotes_fail_like_python() {
        assert!(shell_tokens("echo 'x").is_err());
        assert!(shell_tokens("echo \"x").is_err());
        assert_eq!(commands(shell_tokens("a b > f | c 'd e'").unwrap()), vec![vec!["a", "b"], vec!["c", "'d e'"]]);
    }
}
