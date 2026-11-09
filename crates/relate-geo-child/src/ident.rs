//! Identifier validation and quoting (plan §7.1): a user-supplied label
//! or relationship type must match `[A-Za-z_][A-Za-z0-9_]*`; the result is
//! backtick-quoted before it enters a statement. Anything else is refused
//! with the flag's value named. Property values never splice — they
//! travel as `$rows` parameters.

use relate_geo::error::Error;

/// Validate and backtick-quote a label or relationship type.
pub fn ident(flag_value: &str) -> Result<String, Error> {
    let mut chars = flag_value.chars();
    let first_ok = chars
        .next()
        .map(|c| c.is_ascii_alphabetic() || c == '_')
        .unwrap_or(false);
    let ok = first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(Error::Ident(flag_value.to_string()));
    }
    Ok(format!("`{flag_value}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_idents_quote() {
        assert_eq!(ident("Feature").unwrap(), "`Feature`");
        assert_eq!(ident("_SEGMENT2").unwrap(), "`_SEGMENT2`");
    }

    #[test]
    fn injection_refuses() {
        for bad in ["F` DETACH DELETE n //", "F-L", "2cool", "", "F L", "F;DROP"] {
            assert!(ident(bad).is_err(), "{bad}");
        }
    }
}
