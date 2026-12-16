//! Glossary of dōjō terms (DESIGN §2.5, §6). Data lives in `seed/glossary.toml`
//! and is compiled in by `build.rs`.

/// A glossary term. `key` is ASCII and stable; `romaji` is modified Hepburn with macrons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Term {
    pub key: &'static str,
    /// Usual written form; kana-only terms repeat `kana`.
    pub kanji: &'static str,
    pub kana: &'static str,
    pub romaji: &'static str,
    pub english: &'static str,
    pub notes: Option<&'static str>,
}

static GLOSSARY: &[Term] = include!(concat!(env!("OUT_DIR"), "/glossary.rs"));

/// All terms, in file order.
pub fn glossary() -> &'static [Term] {
    GLOSSARY
}

/// The term with this ASCII key.
pub fn term(key: &str) -> Option<&'static Term> {
    GLOSSARY.iter().find(|t| t.key == key)
}

/// Lowercases and strips macrons and circumflexes, so "dojo", "dōjō" and "dôjô" are equal.
pub fn fold(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\u{0304}' && c != '\u{0302}') // combining macron, circumflex
        .map(|c| match c {
            'ā' | 'â' | 'Ā' | 'Â' => 'a',
            'ē' | 'ê' | 'Ē' | 'Ê' => 'e',
            'ī' | 'î' | 'Ī' | 'Î' => 'i',
            'ō' | 'ô' | 'Ō' | 'Ô' => 'o',
            'ū' | 'û' | 'Ū' | 'Û' => 'u',
            c => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Terms whose key, romaji, kana, kanji or English contains `q`, macron- and
/// case-insensitive. A blank query matches everything.
pub fn search(q: &str) -> impl Iterator<Item = &'static Term> {
    let q = fold(q.trim());
    GLOSSARY.iter().filter(move |t| {
        [t.key, t.romaji, t.kana, t.kanji, t.english]
            .iter()
            .any(|f| fold(f).contains(&q))
    })
}

/// A rank key for display: romaji then kanji, e.g. `nidan` → "nidan 二段".
/// Unknown keys come back unchanged.
pub fn rank_label(key: &str) -> String {
    term(key).map_or_else(|| key.to_owned(), |t| format!("{} {}", t.romaji, t.kanji))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn alnum(s: &str) -> String {
        s.chars().filter(char::is_ascii_alphanumeric).collect()
    }

    #[test]
    fn keys_are_ascii_and_unique() {
        let mut seen = HashSet::new();
        for t in glossary() {
            assert!(
                !t.key.is_empty()
                    && t.key
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "bad key {:?}",
                t.key
            );
            assert!(seen.insert(t.key), "duplicate key {:?}", t.key);
        }
        assert!(glossary().len() >= 80);
    }

    #[test]
    fn romaji_folds_to_key() {
        for t in glossary() {
            assert_eq!(alnum(&fold(t.romaji)), alnum(t.key), "{}", t.key);
        }
    }

    #[test]
    fn fields_are_filled() {
        for t in glossary() {
            assert!(!t.kanji.is_empty() && !t.kana.is_empty() && !t.english.is_empty());
        }
    }

    #[test]
    fn fold_strips_marks() {
        assert_eq!(fold("Dōjō"), "dojo");
        assert_eq!(fold("dôjô"), "dojo");
        assert_eq!(fold("Ō-sensei"), "o-sensei");
        assert_eq!(fold("do\u{0304}jo\u{0304}"), "dojo");
        assert_eq!(fold("一教"), "一教");
    }

    #[test]
    fn search_romaji_without_macrons() {
        assert!(search("dojo").any(|t| t.key == "dojo"));
        assert!(search("KOSHUKAI").any(|t| t.key == "koshukai"));
    }

    #[test]
    fn search_kanji_kana_english() {
        assert_eq!(search("一教").map(|t| t.key).collect::<Vec<_>>(), ["ikkyo"]);
        assert!(search("いっきゅう").any(|t| t.key == "ikkyu"));
        assert!(search("wooden sword").any(|t| t.key == "bokken"));
    }

    #[test]
    fn ikkyu_and_ikkyo_are_distinct() {
        assert_eq!(term("ikkyu").unwrap().kanji, "一級");
        assert_eq!(term("ikkyo").unwrap().kanji, "一教");
    }

    #[test]
    fn rank_labels() {
        assert_eq!(rank_label("nidan"), "nidan 二段");
        assert_eq!(rank_label("ikkyu"), "ikkyū 一級");
        assert_eq!(rank_label("nope"), "nope");
        for k in crate::RANKS {
            let l = rank_label(k);
            assert!(l.contains(' ') && !l.is_ascii(), "{k}: {l}");
        }
    }

    #[test]
    fn rank_keys_exist() {
        const RANKS: &[&str] = &[
            "gokyu", "yonkyu", "sankyu", "nikyu", "ikkyu", "shodan", "nidan", "sandan", "yondan",
            "godan", "rokudan", "nanadan", "hachidan",
        ];
        for k in RANKS {
            assert!(term(k).is_some(), "missing rank {k}");
        }
    }
}
