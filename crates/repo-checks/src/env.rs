//! Every env var `keiko-server` reads must be in its README's config table.

use regex::Regex;

/// Upper-case string literals in `source` (env var names) that `readme` doesn't
/// mention as `` `NAME` ``. Empty means everything is documented.
pub fn undocumented(source: &str, readme: &str) -> Vec<String> {
    let re = Regex::new(r#""([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)""#).unwrap();
    let mut missing: Vec<String> = re
        .captures_iter(source)
        .map(|c| c[1].to_string())
        .filter(|name| !readme.contains(&format!("`{name}`")))
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_undocumented_vars() {
        let src = r#"required("LINK_KEY"); var("NEW_VAR"); var("NEW_VAR"); "not this"; "ABC""#;
        let readme = "| `LINK_KEY` | required |";
        assert_eq!(undocumented(src, readme), ["NEW_VAR"]);
    }

    #[test]
    fn needs_backticks() {
        assert_eq!(undocumented(r#""LINK_KEY""#, "LINK_KEY"), ["LINK_KEY"]);
    }
}
