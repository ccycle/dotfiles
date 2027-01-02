use std::collections::BTreeSet;
use std::iter::Peekable;
use std::vec::IntoIter;

use crate::model::TreeNode;

pub const SAVED: &[(&str, &str)] = &[(
    "human",
    "status:needs_human | status:in_review | status:stale",
)];

#[derive(Debug, PartialEq)]
pub enum Query {
    Term(String),
    Not(Box<Query>),
    All(Vec<Query>),
    Any(Vec<Query>),
}

#[derive(Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Or,
    Not,
    Word(String),
}

fn tokens(text: &str) -> Vec<Token> {
    let mut tokens = vec![];
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            '|' => tokens.push(Token::Or),
            '-' => tokens.push(Token::Not),
            c if c.is_whitespace() => {}
            c => {
                let mut word = c.to_string();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || "()|".contains(c) {
                        break;
                    }
                    word.push(c);
                    chars.next();
                }
                tokens.push(Token::Word(word));
            }
        }
    }
    tokens
}

type Tokens = Peekable<IntoIter<Token>>;

fn any(tokens: &mut Tokens, depth: usize) -> Result<Query, String> {
    let mut groups = vec![all(tokens, depth)?];
    while tokens.next_if_eq(&Token::Or).is_some() {
        groups.push(all(tokens, depth)?);
    }
    Ok(if groups.len() == 1 {
        groups.remove(0)
    } else {
        Query::Any(groups)
    })
}

fn all(tokens: &mut Tokens, depth: usize) -> Result<Query, String> {
    let mut terms = vec![];
    while !matches!(tokens.peek(), None | Some(Token::Or | Token::Close)) {
        terms.push(unary(tokens, depth)?);
    }
    match terms.len() {
        0 => Err("expected a term".into()),
        1 => Ok(terms.remove(0)),
        _ => Ok(Query::All(terms)),
    }
}

fn unary(tokens: &mut Tokens, depth: usize) -> Result<Query, String> {
    match tokens.next() {
        Some(Token::Not) => Ok(Query::Not(Box::new(unary(tokens, depth)?))),
        Some(Token::Open) => {
            let inner = any(tokens, depth)?;
            tokens.next_if_eq(&Token::Close).ok_or("expected )")?;
            Ok(inner)
        }
        Some(Token::Word(word)) => match word.strip_prefix('@') {
            Some(name) => {
                let (_, text) = SAVED
                    .iter()
                    .find(|(saved, _)| *saved == name)
                    .ok_or(format!("no saved query @{name}"))?;
                parse_at(text, depth + 1)
            }
            None => Ok(Query::Term(word)),
        },
        other => Err(format!("unexpected {other:?}")),
    }
}

fn parse_at(text: &str, depth: usize) -> Result<Query, String> {
    if depth > SAVED.len() {
        return Err("saved queries refer to each other in a cycle".into());
    }
    let mut tokens = tokens(text).into_iter().peekable();
    let query = any(&mut tokens, depth)?;
    match tokens.next() {
        None => Ok(query),
        Some(extra) => Err(format!("unexpected {extra:?}")),
    }
}

pub fn parse(text: &str) -> Result<Query, String> {
    if text.trim().is_empty() {
        return Ok(Query::All(vec![]));
    }
    parse_at(text, 0).map_err(|e| format!("query {text:?}: {e}"))
}

impl Query {
    pub fn matches(&self, attrs: &[String]) -> bool {
        match self {
            Query::Term(term) => attrs.iter().any(|a| a == term),
            Query::Not(inner) => !inner.matches(attrs),
            Query::All(all) => all.iter().all(|q| q.matches(attrs)),
            Query::Any(any) => any.iter().any(|q| q.matches(attrs)),
        }
    }
}

pub struct Shown<'a> {
    pub node: &'a TreeNode,
    pub matched: bool,
}

pub fn line(s: &Shown) -> String {
    let n = s.node;
    let mark = if s.matched { "*" } else { " " };
    let refs = match n.refs.as_slice() {
        [] => String::new(),
        refs => format!("  (after: {})", refs.join(", ")),
    };
    let indent = "  ".repeat(n.depth);
    format!("{mark} {indent}{}{refs}  [{}]", n.label, n.attrs.join(" "))
}

pub fn filter<'a>(nodes: &'a [TreeNode], query: &Query) -> Vec<Shown<'a>> {
    let mut kept = BTreeSet::new();
    for node in nodes.iter().filter(|n| query.matches(&n.attrs)) {
        let mut id = Some(&node.id);
        while let Some(current) = id {
            kept.insert(current.as_str());
            id = nodes
                .iter()
                .find(|n| n.id == *current)
                .and_then(|n| n.parent.as_ref());
        }
    }
    nodes
        .iter()
        .filter(|n| kept.contains(n.id.as_str()))
        .map(|node| Shown {
            node,
            matched: query.matches(&node.attrs),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(t: &str) -> Query {
        Query::Term(t.into())
    }

    fn attrs(text: &str) -> Vec<String> {
        text.split_whitespace().map(Into::into).collect()
    }

    #[test]
    fn parses_and_or_not_and_groups() {
        let parsed = parse("a:b -c | (d -(e | f))").unwrap();
        let expected = Query::Any(vec![
            Query::All(vec![term("a:b"), Query::Not(Box::new(term("c")))]),
            Query::All(vec![
                term("d"),
                Query::Not(Box::new(Query::Any(vec![term("e"), term("f")]))),
            ]),
        ]);
        assert_eq!(parsed, expected);
    }

    #[test]
    fn rejects_malformed_queries() {
        for bad in ["a |", "(", "()", "(a", "a)", "@nope", "-"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_empty_query_matches_every_node() {
        for empty in ["", " \t "] {
            let query = parse(empty).unwrap();
            assert!(
                query.matches(&attrs("type:issue status:in_progress")),
                "{empty:?}"
            );
            assert!(query.matches(&[]), "{empty:?}");
        }
    }

    #[test]
    fn matches_attributes() {
        let query = parse("status:in_review priority:p0 | type:question open").unwrap();
        assert!(query.matches(&attrs("status:in_review priority:p0")));
        assert!(query.matches(&attrs("type:question open")));
        assert!(!query.matches(&attrs("type:question answered")));
    }

    #[test]
    fn saved_human_query_expands() {
        let human = parse("@human").unwrap();
        assert!(human.matches(&attrs("type:issue status:needs_human")));
        assert!(human.matches(&attrs("type:issue status:in_review")));
        assert!(human.matches(&attrs("type:issue status:stale")));
        assert!(!human.matches(&attrs("type:issue status:deferred")));
        assert!(!human.matches(&attrs("type:issue status:in_progress")));
        assert!(!human.matches(&attrs("type:issue status:completed")));
        assert!(parse("@human -type:question").is_ok());
    }

    #[test]
    fn filter_keeps_matches_and_their_ancestors_only() {
        let node = |id: &str, parent: Option<&str>, a: &str| TreeNode {
            id: id.into(),
            parent: parent.map(Into::into),
            depth: 0,
            label: id.into(),
            refs: vec![],
            attrs: attrs(a),
        };
        let nodes = [
            node("t", None, "type:issue"),
            node("a", Some("t"), "type:attempt"),
            node("h", Some("a"), "hit"),
            node("c", Some("t"), "type:check"),
            node("u", None, "type:issue"),
        ];
        let shown: Vec<_> = filter(&nodes, &term("hit"))
            .iter()
            .map(|s| (s.node.id.as_str(), s.matched))
            .collect();
        assert_eq!(shown, [("t", false), ("a", false), ("h", true)]);
    }
}
