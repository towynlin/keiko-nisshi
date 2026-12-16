//! Enums matching DESIGN §6 column values.

use core::fmt;
use core::str::FromStr;

/// Returned by `FromStr` when a string is not a known column value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub kind: &'static str,
    pub value: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown {}: {:?}", self.kind, self.value)
    }
}

impl std::error::Error for ParseError {}

macro_rules! str_enum {
    ($(#[$m:meta])* $name:ident, $kind:literal { $($variant:ident => $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $s),+ }
            }
        }

        impl FromStr for $name {
            type Err = ParseError;
            fn from_str(s: &str) -> Result<Self, ParseError> {
                match s {
                    $($s => Ok($name::$variant),)+
                    _ => Err(ParseError { kind: $kind, value: s.to_owned() }),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

str_enum!(
    /// `sessions.type`
    SessionType, "session type" { Class => "class", Seminar => "seminar", Visit => "visit" }
);

str_enum!(
    /// `sessions.source`
    Source, "source" {
        Arrive => "arrive", Leave => "leave", Nfc => "nfc", Manual => "manual", Backfill => "backfill",
    }
);

str_enum!(
    /// `entries.kind`
    EntryKind, "entry kind" { Reflection => "reflection", Intention => "intention", Hansei => "hansei" }
);

str_enum!(
    /// `rank_requirements.count_mode`
    CountMode, "count mode" { Days => "days", Sessions => "sessions" }
);

str_enum!(
    /// `rank_requirements.counts_from`
    CountsFrom, "counts from" { Awarded => "awarded", Registered => "registered" }
);

str_enum!(
    /// `rank_requirements.status`
    RequirementStatus, "requirement status" {
        Verified => "verified", Inherited => "inherited", Proposed => "proposed",
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for t in SessionType::ALL {
            assert_eq!(t.as_str().parse::<SessionType>(), Ok(*t));
        }
        for s in Source::ALL {
            assert_eq!(s.as_str().parse::<Source>(), Ok(*s));
        }
        for k in EntryKind::ALL {
            assert_eq!(k.as_str().parse::<EntryKind>(), Ok(*k));
        }
        for m in CountMode::ALL {
            assert_eq!(m.as_str().parse::<CountMode>(), Ok(*m));
        }
        for c in CountsFrom::ALL {
            assert_eq!(c.as_str().parse::<CountsFrom>(), Ok(*c));
        }
        for s in RequirementStatus::ALL {
            assert_eq!(s.as_str().parse::<RequirementStatus>(), Ok(*s));
        }
        assert_eq!(SessionType::Visit.as_str(), "visit");
        assert_eq!(Source::Nfc.as_str(), "nfc");
        assert_eq!(EntryKind::Hansei.as_str(), "hansei");
    }

    #[test]
    fn rejects_unknown() {
        assert!("Class".parse::<SessionType>().is_err());
        assert!("".parse::<Source>().is_err());
        assert!("note".parse::<EntryKind>().is_err());
    }
}
