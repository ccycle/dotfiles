use crate::{Error, Result};

const QUOTES: &str = "'\"";
const ESCAPE: char = '\\';
const ESCAPED_QUOTES: &str = "\"";

pub struct Lexer {
    pub whitespace: &'static str,
    pub punctuation: &'static str,
    pub commenters: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Whitespace,
    Word,
    Punctuation,
    Quote(char),
    Escape,
    Eof,
}

impl Lexer {
    pub const SPLIT: Lexer = Lexer { whitespace: " \t\r\n", punctuation: "", commenters: "" };

    pub fn tokens(&self, text: &str) -> Result<Vec<String>> {
        let chars: Vec<char> = text.chars().collect();
        let mut run = Run { lexer: self, chars, pos: 0, state: State::Whitespace, pushback: Vec::new() };
        let mut tokens = Vec::new();
        while let Some(token) = run.read_token()? {
            tokens.push(token);
        }
        Ok(tokens)
    }
}

struct Run<'a> {
    lexer: &'a Lexer,
    chars: Vec<char>,
    pos: usize,
    state: State,
    pushback: Vec<char>,
}

impl Run<'_> {
    fn next_char(&mut self) -> Option<char> {
        if let Some(c) = self.pushback.pop() {
            return Some(c);
        }
        let c = self.chars.get(self.pos).copied();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn skip_line(&mut self) {
        while let Some(&c) = self.chars.get(self.pos) {
            self.pos += 1;
            if c == '\n' {
                break;
            }
        }
    }

    fn read_token(&mut self) -> Result<Option<String>> {
        let lx = self.lexer;
        let mut quoted = false;
        let mut escaped_state = State::Word;
        let mut token = String::new();
        loop {
            if self.state == State::Eof {
                token.clear();
                break;
            }
            let next = self.next_char();
            match self.state {
                State::Eof => unreachable!(),
                State::Whitespace => match next {
                    None => {
                        self.state = State::Eof;
                        break;
                    }
                    Some(c) if lx.whitespace.contains(c) => {
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                    Some(c) if lx.commenters.contains(c) => self.skip_line(),
                    Some(ESCAPE) => {
                        escaped_state = State::Word;
                        self.state = State::Escape;
                    }
                    Some(c) if lx.punctuation.contains(c) => {
                        token.push(c);
                        self.state = State::Punctuation;
                    }
                    Some(c) if QUOTES.contains(c) => self.state = State::Quote(c),
                    Some(c) => {
                        token.push(c);
                        self.state = State::Word;
                    }
                },
                State::Quote(q) => {
                    quoted = true;
                    match next {
                        None => return Err(Error::value("No closing quotation")),
                        Some(c) if c == q => self.state = State::Word,
                        Some(ESCAPE) if ESCAPED_QUOTES.contains(q) => {
                            escaped_state = State::Quote(q);
                            self.state = State::Escape;
                        }
                        Some(c) => token.push(c),
                    }
                }
                State::Escape => {
                    let Some(c) = next else {
                        return Err(Error::value("No escaped character"));
                    };
                    if let State::Quote(q) = escaped_state {
                        if c != ESCAPE && c != q {
                            token.push(ESCAPE);
                        }
                    }
                    token.push(c);
                    self.state = escaped_state;
                }
                State::Word | State::Punctuation => match next {
                    None => {
                        self.state = State::Eof;
                        break;
                    }
                    Some(c) if lx.whitespace.contains(c) => {
                        self.state = State::Whitespace;
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                    Some(c) if lx.commenters.contains(c) => {
                        self.skip_line();
                        self.state = State::Whitespace;
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                    Some(c) if self.state == State::Punctuation => {
                        if lx.punctuation.contains(c) {
                            token.push(c);
                        } else {
                            if !lx.whitespace.contains(c) {
                                self.pushback.push(c);
                            }
                            self.state = State::Whitespace;
                            break;
                        }
                    }
                    Some(c) if QUOTES.contains(c) => self.state = State::Quote(c),
                    Some(ESCAPE) => {
                        escaped_state = State::Word;
                        self.state = State::Escape;
                    }
                    Some(c) if !lx.punctuation.contains(c) => token.push(c),
                    Some(c) => {
                        self.pushback.push(c);
                        self.state = State::Whitespace;
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                },
            }
        }
        if !quoted && token.is_empty() {
            return Ok(None);
        }
        Ok(Some(token))
    }
}

pub fn split(text: &str) -> Result<Vec<String>> {
    Lexer::SPLIT.tokens(text)
}

pub fn quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    let safe = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if s.chars().all(safe) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

pub fn join(words: &[String]) -> String {
    words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUNCT: Lexer = Lexer { whitespace: " \t\r\n", punctuation: "();<>|&", commenters: "#" };

    #[test]
    fn split_handles_quotes_and_escapes() {
        assert_eq!(split(r#"a 'b c' "d \" \x" e\ f """#).unwrap(), vec!["a", "b c", r#"d " \x"#, "e f", ""]);
        assert!(split("'open").is_err());
        assert!(split("x\\").is_err());
    }

    #[test]
    fn punctuation_splits_operators_and_comments() {
        assert_eq!(PUNCT.tokens("a|b && c;d # tail\ne").unwrap(), vec!["a", "|", "b", "&&", "c", ";", "d", "e"]);
        assert_eq!(PUNCT.tokens("x#y").unwrap(), vec!["x"]);
    }

    #[test]
    fn quote_matches_python() {
        assert_eq!(quote(""), "''");
        assert_eq!(quote("a/b.c"), "a/b.c");
        assert_eq!(quote("it's"), "'it'\"'\"'s'");
    }
}
