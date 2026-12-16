//! Pure domain logic for keiko-nisshi. No I/O, no clock, no ID generation:
//! callers pass IDs and times in. Builds for native and `wasm32-unknown-unknown`.

mod count;
mod glossary;
mod questions;
mod session;
pub mod sync;
mod types;

pub use count::{ByType, DayCount, Tally, count_days};
pub use glossary::{Term, fold, glossary, search, term};
pub use questions::{QUESTIONS, Question, pick_question};
pub use session::{
    CheckinEvent, LastSession, REOPEN_WINDOW, SessionAction, local_date, session_action,
};
pub use types::{EntryKind, ParseError, SessionType, Source};
