//! Organizations and rank requirements from `seed/requirements/*.toml`, embedded at
//! build time. Loaded at startup; a bad seed stops startup. User rows are never touched.

use std::collections::{HashMap, HashSet};

use keiko_core::{CountMode, CountsFrom, RANKS, Requirement, RequirementStatus};
use serde::Deserialize;
use sqlx::SqlitePool;

use crate::store::{self, OrgInfo, RequirementInfo};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/seed_requirements.rs"));
}

/// Validated seed data.
#[derive(Debug, Clone, PartialEq)]
pub struct Seed {
    pub orgs: Vec<OrgInfo>,
    pub requirements: Vec<RequirementInfo>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    org: OrgSeed,
    #[serde(default)]
    requirements: Vec<ReqSeed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrgSeed {
    id: String,
    name: String,
    url: Option<String>,
    parent_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReqSeed {
    rank: String,
    min_days: Option<u32>,
    min_months: Option<u32>,
    count_mode: Option<String>,
    counts_from: Option<String>,
    status: String,
    source_url: Option<String>,
    other: Option<toml::Table>,
}

/// Org ids: `[a-z0-9-]{1,64}`.
pub fn valid_org_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The seed compiled into the binary.
pub fn embedded() -> Result<Seed, String> {
    parse(embedded::FILES)
}

/// Parse and validate `(file name, contents)` pairs. Each file is named `<org id>.toml`.
pub fn parse(files: &[(&str, &str)]) -> Result<Seed, String> {
    let mut orgs = Vec::new();
    let mut requirements = Vec::new();
    for (name, text) in files {
        let err = |m: String| format!("seed/requirements/{name}: {m}");
        let f: File = toml::from_str(text).map_err(|e| err(e.to_string()))?;
        let o = f.org;
        if !valid_org_id(&o.id) {
            return Err(err(format!("bad org id {:?}", o.id)));
        }
        if *name != format!("{}.toml", o.id) {
            return Err(err(format!("file name must be {}.toml", o.id)));
        }
        if o.name.trim().is_empty() {
            return Err(err("empty org name".into()));
        }
        let mut ranks = HashSet::new();
        for r in f.requirements {
            if !RANKS.contains(&r.rank.as_str()) {
                return Err(err(format!("unknown rank {:?}", r.rank)));
            }
            if !ranks.insert(r.rank.clone()) {
                return Err(err(format!("duplicate rank {:?}", r.rank)));
            }
            let parse_err = |e: String| err(format!("{}: {e}", r.rank));
            let status: RequirementStatus =
                r.status.parse().map_err(|e| parse_err(format!("{e}")))?;
            let count_mode: CountMode = r
                .count_mode
                .as_deref()
                .unwrap_or("days")
                .parse()
                .map_err(|e| parse_err(format!("{e}")))?;
            let counts_from: CountsFrom = r
                .counts_from
                .as_deref()
                .unwrap_or("awarded")
                .parse()
                .map_err(|e| parse_err(format!("{e}")))?;
            if status == RequirementStatus::Verified && r.source_url.is_none() {
                return Err(parse_err("verified needs source_url".into()));
            }
            let other = r
                .other
                .map(|t| serde_json::to_string(&t))
                .transpose()
                .map_err(|e| parse_err(e.to_string()))?;
            requirements.push(RequirementInfo {
                requirement: Requirement {
                    org_id: o.id.clone(),
                    rank: r.rank,
                    min_days: r.min_days,
                    min_months: r.min_months,
                    count_mode,
                    counts_from,
                    status,
                    source_url: r.source_url,
                },
                other,
            });
        }
        orgs.push(OrgInfo {
            id: o.id,
            name: o.name,
            url: o.url,
            parent_id: o.parent_id,
        });
    }
    let parents: HashMap<&str, Option<&str>> = orgs
        .iter()
        .map(|o| (o.id.as_str(), o.parent_id.as_deref()))
        .collect();
    if parents.len() != orgs.len() {
        return Err("seed/requirements: duplicate org id".into());
    }
    for o in &orgs {
        // Walk to the root; more steps than orgs means a cycle.
        let mut id = o.id.as_str();
        for _ in 0..=orgs.len() {
            match parents[id] {
                None => break,
                Some(p) if parents.contains_key(p) => id = p,
                Some(p) => return Err(format!("org {}: unknown parent {p:?}", o.id)),
            }
        }
        if parents[id].is_some() {
            return Err(format!("org {}: parent_id cycle", o.id));
        }
    }
    Ok(Seed { orgs, requirements })
}

/// Upsert the seed's orgs and requirements in one transaction.
pub async fn load(db: &SqlitePool, seed: &Seed) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    // Parents may come later in the list, so set `parent_id` after every org exists.
    for o in &seed.orgs {
        store::upsert_org(&mut *tx, o).await?;
    }
    for o in &seed.orgs {
        store::set_org_parent(&mut *tx, &o.id, o.parent_id.as_deref()).await?;
    }
    for r in &seed.requirements {
        store::upsert_requirement(&mut *tx, r).await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_seed_is_valid() {
        let s = embedded().unwrap();
        let ids: Vec<_> = s.orgs.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["aikikai-hombu", "shimbokukai"]);
        let sandan = s
            .requirements
            .iter()
            .find(|r| r.requirement.org_id == "aikikai-hombu" && r.requirement.rank == "sandan")
            .unwrap();
        assert_eq!(sandan.requirement.min_days, Some(300));
        assert_eq!(sandan.requirement.min_months, Some(24));
        assert_eq!(sandan.requirement.status, RequirementStatus::Verified);
    }

    #[test]
    fn bad_seed_is_rejected() {
        let org = "[org]\nid = \"a\"\nname = \"A\"\n";
        assert!(parse(&[("a.toml", org)]).is_ok());
        for (name, text) in [
            ("b.toml", org.to_owned()),
            ("a.toml", org.replace("\"a\"", "\"A\"")),
            ("a.toml", format!("{org}extra = 1\n")),
            ("a.toml", format!("{org}parent_id = \"zz\"\n")),
            ("a.toml", format!("{org}parent_id = \"a\"\n")),
            (
                "a.toml",
                format!("{org}[[requirements]]\nrank = \"sandan\"\nstatus = \"maybe\"\n"),
            ),
            (
                "a.toml",
                format!("{org}[[requirements]]\nrank = \"jedi\"\nstatus = \"proposed\"\n"),
            ),
            (
                "a.toml",
                format!("{org}[[requirements]]\nrank = \"sandan\"\nstatus = \"verified\"\n"),
            ),
        ] {
            assert!(parse(&[(name, &text)]).is_err(), "{text}");
        }
        assert!(parse(&[("a.toml", org), ("a.toml", org)]).is_err());
    }
}
