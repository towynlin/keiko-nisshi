//! Rank progress: `GET /api/progress` and `GET /api/requirements` (cookie required).
//! The JSON shapes are server-side DTOs over `keiko_core::Progress`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use jiff::Timestamp;
use jiff::civil::Date;
use keiko_core::{ByType, CountMode, Org, Progress, Requirement, local_date, rank_progress};
use serde::Serialize;
use sqlx::SqlitePool;

use crate::app::AppState;
use crate::auth::ApiUser;
use crate::store::{self, OrgInfo, RequirementInfo, StoredRank};

/// The current rank and its progress on `today`, or `None` without a rank.
pub async fn current_progress(
    db: &SqlitePool,
    today: Date,
) -> Result<Option<(StoredRank, Progress)>, sqlx::Error> {
    let Some(rank) = store::current_rank(db).await? else {
        return Ok(None);
    };
    let orgs: Vec<Org> = store::organizations(db)
        .await?
        .into_iter()
        .map(|o| Org {
            id: o.id,
            parent_id: o.parent_id,
        })
        .collect();
    let memberships = store::memberships(db).await?;
    let reqs: Vec<Requirement> = store::requirements(db)
        .await?
        .into_iter()
        .map(|r| r.requirement)
        .collect();
    let sessions = store::session_days(db).await?;
    let p = rank_progress(&rank.rank, &orgs, &memberships, &reqs, sessions, today);
    Ok(Some((rank, p)))
}

#[derive(Serialize)]
pub struct RankJson {
    pub id: String,
    pub rank: String,
    pub awarded_on: String,
    pub registered_on: Option<String>,
    pub org_id: Option<String>,
    pub days_before_app: u32,
}

#[derive(Serialize)]
pub struct RequirementJson {
    pub org_id: String,
    pub rank: String,
    pub min_days: Option<u32>,
    pub min_months: Option<u32>,
    pub count_mode: &'static str,
    pub counts_from: &'static str,
    pub status: &'static str,
    pub source_url: Option<String>,
    /// Parsed `other` checklist, e.g. `{"min_age": 15}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<serde_json::Value>,
}

impl RequirementJson {
    fn new(r: &Requirement, other: Option<&str>) -> Self {
        Self {
            org_id: r.org_id.clone(),
            rank: r.rank.clone(),
            min_days: r.min_days,
            min_months: r.min_months,
            count_mode: r.count_mode.as_str(),
            counts_from: r.counts_from.as_str(),
            status: r.status.as_str(),
            source_url: r.source_url.clone(),
            other: other.and_then(|o| serde_json::from_str(o).ok()),
        }
    }
}

#[derive(Serialize)]
pub struct ByTypeJson {
    pub class: u32,
    pub seminar: u32,
    pub visit: u32,
}

impl From<ByType> for ByTypeJson {
    fn from(b: ByType) -> Self {
        Self {
            class: b.class,
            seminar: b.seminar,
            visit: b.visit,
        }
    }
}

#[derive(Serialize)]
pub struct CountJson {
    /// `days` or `sessions`: the requirement's mode, `days` if none.
    pub mode: &'static str,
    /// Includes `before_app`.
    pub total: u32,
    pub before_app: u32,
    /// Logged sessions only.
    pub by_type: ByTypeJson,
}

#[derive(Serialize)]
pub struct ProgressJson {
    pub next_rank: Option<&'static str>,
    /// The org whose rules apply.
    pub org_id: Option<String>,
    /// Where the requirement came from: `org_id` or an ancestor.
    pub source_org_id: Option<String>,
    pub inherited: bool,
    pub requirement: Option<RequirementJson>,
    pub start: String,
    pub count: CountJson,
    pub target_days: Option<u32>,
    pub months_elapsed: u32,
    pub min_months: Option<u32>,
    pub months_met_on: Option<String>,
    pub satisfied: bool,
}

impl ProgressJson {
    pub fn new(rank: &StoredRank, p: &Progress) -> Self {
        let mode = p
            .requirement
            .as_ref()
            .map_or(CountMode::Days, |r| r.count_mode);
        Self {
            next_rank: p.next_rank,
            org_id: p.org_id.clone(),
            source_org_id: p.requirement.as_ref().map(|r| r.org_id.clone()),
            inherited: p.inherited,
            requirement: p
                .requirement
                .as_ref()
                .map(|r| RequirementJson::new(r, None)),
            start: p.start.to_string(),
            count: CountJson {
                mode: mode.as_str(),
                total: p.count.total,
                before_app: rank.rank.days_before_app,
                by_type: p.count.by_type.into(),
            },
            target_days: p.target_days,
            months_elapsed: p.months_elapsed,
            min_months: p.min_months,
            months_met_on: p.months_met_on.map(|d| d.to_string()),
            satisfied: p.satisfied,
        }
    }
}

#[derive(Serialize)]
pub struct OrgJson {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub parent_id: Option<String>,
}

fn internal_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "rank query failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "ok": false, "error": "storage error" })),
    )
        .into_response()
}

/// `{"ok": true, "rank": RankJson | null, "progress": ProgressJson | null}`.
pub async fn progress(_: ApiUser, State(state): State<AppState>) -> Response {
    let today = local_date(Timestamp::now(), &state.home_tz);
    let found = match current_progress(&state.db, today).await {
        Ok(v) => v,
        Err(e) => return internal_error(e),
    };
    let (rank, progress) = match &found {
        Some((r, p)) => (
            Some(RankJson {
                id: r.id.clone(),
                rank: r.rank.rank.clone(),
                awarded_on: r.rank.awarded_on.to_string(),
                registered_on: r.rank.registered_on.map(|d| d.to_string()),
                org_id: r.rank.org_id.clone(),
                days_before_app: r.rank.days_before_app,
            }),
            Some(ProgressJson::new(r, p)),
        ),
        None => (None, None),
    };
    Json(serde_json::json!({ "ok": true, "rank": rank, "progress": progress })).into_response()
}

/// `{"ok": true, "orgs": [OrgJson], "requirements": [RequirementJson]}`.
pub async fn requirements(_: ApiUser, State(state): State<AppState>) -> Response {
    let loaded = async {
        Ok::<_, sqlx::Error>((
            store::organizations(&state.db).await?,
            store::requirements(&state.db).await?,
        ))
    }
    .await;
    let (orgs, reqs) = match loaded {
        Ok(v) => v,
        Err(e) => return internal_error(e),
    };
    let orgs: Vec<OrgJson> = orgs
        .into_iter()
        .map(|o: OrgInfo| OrgJson {
            id: o.id,
            name: o.name,
            url: o.url,
            parent_id: o.parent_id,
        })
        .collect();
    let reqs: Vec<RequirementJson> = reqs
        .iter()
        .map(|r: &RequirementInfo| RequirementJson::new(&r.requirement, r.other.as_deref()))
        .collect();
    Json(serde_json::json!({ "ok": true, "orgs": orgs, "requirements": reqs })).into_response()
}
