//! Pure domain logic for keiko-nisshi. No I/O, no clock, no ID generation:
//! callers pass IDs and times in. Builds for native and `wasm32-unknown-unknown`.

mod count;
mod glossary;
mod questions;
mod rank;
mod session;
pub mod sync;
mod types;

pub use count::{ByType, DayCount, Tally, count_days};
pub use glossary::{Term, fold, glossary, rank_label, search, term};
pub use questions::{QUESTIONS, Question, pick_question};
pub use rank::{Membership, Org, Progress, RANKS, Rank, Requirement, next_rank, rank_progress};
pub use session::{
    CheckinEvent, LastSession, REOPEN_WINDOW, SessionAction, local_date, session_action,
};
pub use types::{
    CountMode, CountsFrom, EntryKind, ParseError, RequirementStatus, SessionType, Source,
};
