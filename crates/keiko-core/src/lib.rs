//! Pure domain logic for keiko-nisshi. No I/O, no clock, no ID generation:
//! callers pass IDs and times in. Builds for native and `wasm32-unknown-unknown`.

mod count;
mod glossary;
mod progress;
mod questions;
mod rank;
mod session;
pub mod sync;
mod types;

pub use count::{ByType, DayCount, Tally, count_days};
pub use glossary::{Term, fold, glossary, rank_label, search, term};
pub use progress::{
    Catalog, CatalogOrg, MembershipChangeError, change_membership, current_membership_row,
    current_rank_row, home_today, progress_from_rows, session_day,
};
pub use questions::{QUESTIONS, Question, pick_question};
pub use rank::{
    Membership, Org, Progress, RANKS, Rank, Requirement, current_membership, current_rank,
    next_rank, rank_progress,
};
pub use session::{
    CheckinEvent, LastSession, REOPEN_WINDOW, SessionAction, local_date, session_action,
};
pub use types::{
    CountMode, CountsFrom, EntryKind, ParseError, RequirementStatus, SessionType, Source,
};
