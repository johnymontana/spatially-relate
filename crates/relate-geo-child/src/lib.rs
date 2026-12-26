//! `relate-geo-child` — the session layer: chunked writes counted from
//! the host's results, the store-capacity guard, adaptive paged reads,
//! schema DDL, the run record and its summary, and identifier quoting.
//! [`Session`] is the trait a package drives; [`McpSession`] implements
//! it over `relate-wire` stdio (a package's `main` is [`run`] plus its
//! envelope type and import closure), and the wasm bridge
//! (`relate-geo-web`) implements it over the embedded engine's
//! `execute`.

pub mod columns;
mod control;
pub mod ident;
pub mod privacy;
pub mod request;
pub mod run;
pub mod session;
pub mod statements;
pub mod testing;
pub mod upload;

pub use ident::ident;
pub use run::{continuation, Counts, Phase, Run, Status, Summary};
pub use session::{run, McpSession, RealSession, Session, SessionError, WriteReport, WriteStatus};

/// Validate a raw `--where`-style Cypher fragment before it is spliced
/// into a read statement as `AND (<fragment>)`. Fragments cannot be
/// parameterised, so this is the guard: no statement separators, no
/// comments, brackets balanced (so the fragment cannot close the
/// parenthesis it is wrapped in), and no writing or procedure keywords.
/// String literals and property names are not inspected. The host's
/// `read_cypher` tool independently refuses any statement that is not a
/// read.
pub fn check_fragment(flag: &str, fragment: &str) -> Result<(), String> {
    const FORBIDDEN: &[&str] = &[
        "CREATE", "MERGE", "SET", "DELETE", "DETACH", "REMOVE", "DROP", "CALL", "LOAD", "FOREACH",
    ];
    let bad = |what: &str| Err(format!("--{flag} may not contain {what}: '{fragment}'"));
    let mut depth: i64 = 0;
    let mut quote: Option<char> = None;
    let mut word = String::new();
    let mut after_dot = false;
    let mut prev = ' ';
    let mut chars = fragment.chars().chain(std::iter::once(' ')).peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' && q != '`' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            prev = c;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            if word.is_empty() {
                after_dot = prev == '.';
            }
            word.push(c);
            prev = c;
            continue;
        }
        if !word.is_empty() {
            if !after_dot && FORBIDDEN.contains(&word.to_uppercase().as_str()) {
                return bad(&format!("the keyword {}", word.to_uppercase()));
            }
            word.clear();
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            ';' => return bad("';'"),
            '/' if matches!(chars.peek(), Some('/') | Some('*')) => return bad("comments"),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return bad("an unbalanced closing bracket");
                }
            }
            _ => {}
        }
        prev = c;
    }
    if quote.is_some() {
        return bad("an unterminated quote");
    }
    if depth != 0 {
        return bad("unbalanced brackets");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_fragment;

    #[test]
    fn fragments_are_predicates_only() {
        assert!(check_fragment("from-where", "n.floors > 10 AND n.name STARTS WITH 'A'").is_ok());
        assert!(check_fragment("from-where", "n.band = 800").is_ok());
        assert!(check_fragment("from-where", "n.offset_m < 5").is_ok());
        assert!(check_fragment("from-where", "true) DETACH DELETE n //").is_err());
        assert!(check_fragment("from-where", "true; MATCH (m) DELETE m").is_err());
        assert!(check_fragment("to-where", "n.x = 1 /* hi */").is_err());
        assert!(check_fragment("to-where", "n.x = 1) RETURN n UNION MATCH (n").is_err());
        // Property names and string literals are not keywords.
        assert!(check_fragment("to-where", "n.set = 'DELETE; me' AND n.`create` = 1").is_ok());
        assert!(check_fragment("to-where", "n.name = 'unterminated").is_err());
        assert!(check_fragment(
            "to-where",
            "point.distance(n.loc, point({longitude: 1, latitude: 2})) < 5"
        )
        .is_ok());
    }
}
