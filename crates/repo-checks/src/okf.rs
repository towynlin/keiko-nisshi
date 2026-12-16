//! OKF v0.3 bundle checks, ported from the upstream reference validator
//! (`skills/okf-generate/scripts/validate.py`). Errors and warnings only; every
//! finding fails the build (the reference's `--strict`). Codes match upstream.
//! Not ported: info findings, the v0.2 root-path fallback, Attested Computation
//! contracts (reported as unsupported), plus `index.md` completeness (repo rule).

use std::collections::HashSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use yaml_rust2::{Yaml, YamlLoader};

#[derive(Debug, PartialEq)]
pub struct Finding {
    pub path: String,
    pub line: usize,
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{}:{}: {} {}",
            self.path, self.line, self.code, self.message
        )
    }
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}
re!(
    DATETIME,
    r"^\d{4}-(\d{2})-(\d{2})[Tt](\d{2}):(\d{2}):(\d{2})(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$"
);
re!(DATE, r"^\d{4}-(\d{2})-(\d{2})$");
re!(ACTOR, r"^([^\s/:]+/\S+|[A-Za-z][A-Za-z0-9+.-]*:\S+)$");
re!(SPDX, r"^[A-Za-z0-9.+-]+( (AND|OR|WITH) [A-Za-z0-9.+-]+)*$");
re!(LINK, r#"\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)"#);
re!(FOOTNOTE, r"\[\^([^\]\s]+)\]");
re!(INLINE_CODE, r"`[^`]*`");
re!(SCHEME, r"^[a-zA-Z][a-zA-Z0-9+.-]*:");
re!(INDEX_LINK, r"\]\(([^)#\s]+)");

const STATUSES: [&str; 3] = ["draft", "stable", "deprecated"];

enum Front {
    Absent,
    Ok(Yaml, String, usize),
    Bad(&'static str, usize, String),
}

fn split_frontmatter(text: &str) -> Front {
    let lines: Vec<&str> = text.lines().collect();
    if lines.first().map(|l| l.trim_end_matches('\r')) != Some("---") {
        return Front::Absent;
    }
    let Some(end) = (1..lines.len()).find(|&i| lines[i].trim_end_matches('\r') == "---") else {
        return Front::Bad("E002", 1, "the closing --- line is missing".into());
    };
    let block = lines[1..end].join("\n");
    let body = lines[end + 1..].join("\n");
    match YamlLoader::load_from_str(&block) {
        Ok(docs) => match docs.into_iter().next().unwrap_or(Yaml::Null) {
            Yaml::Null => Front::Ok(Yaml::Hash(Default::default()), body, end + 2),
            h @ Yaml::Hash(_) => Front::Ok(h, body, end + 2),
            _ => Front::Bad("E002", 1, "frontmatter is not a YAML mapping".into()),
        },
        Err(e) if e.to_string().contains("duplicated key") => Front::Bad(
            "E007",
            e.marker().line() + 1,
            format!("frontmatter repeats a key: {e} (section 4)"),
        ),
        Err(e) => Front::Bad(
            "E002",
            1,
            format!("frontmatter does not parse: {e} (section 4)"),
        ),
    }
}

fn has_frontmatter(text: &str) -> bool {
    text.lines().next().map(|l| l.trim_end_matches('\r')) == Some("---")
}

fn blank(v: &Yaml) -> bool {
    match v {
        Yaml::Null | Yaml::BadValue => true,
        Yaml::String(s) => s.is_empty(),
        Yaml::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn as_list(v: &Yaml) -> Vec<&Yaml> {
    match v {
        _ if blank(v) => vec![],
        Yaml::Array(a) => a.iter().collect(),
        other => vec![other],
    }
}

fn get<'a>(m: &'a Yaml, key: &str) -> &'a Yaml {
    &m[key]
}

/// The two RFC 3339 forms section 5 allows, with basic range checks.
fn timestamp_ok(v: &Yaml) -> Option<bool> {
    let s = v.as_str()?;
    let ranged = |c: &regex::Captures, i: usize, lo: u32, hi: u32| {
        c[i].parse::<u32>().is_ok_and(|n| (lo..=hi).contains(&n))
    };
    if let Some(c) = DATE.captures(s) {
        return (ranged(&c, 1, 1, 12) && ranged(&c, 2, 1, 31)).then_some(true);
    }
    let c = DATETIME.captures(s)?;
    let ok = ranged(&c, 1, 1, 12)
        && ranged(&c, 2, 1, 31)
        && ranged(&c, 3, 0, 23)
        && ranged(&c, 4, 0, 59)
        && ranged(&c, 5, 0, 60);
    ok.then_some(false)
}

/// Lines outside fenced and indented code, with inline code removed.
fn prose_lines(body: &str) -> Vec<(usize, String)> {
    let mut out = vec![];
    let mut fence: Option<&str> = None;
    for (i, line) in body.lines().enumerate() {
        let s = line.trim_start();
        if let Some(f) = fence {
            if s.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if s.starts_with("```") || s.starts_with("~~~") {
            fence = Some(&s[..3]);
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        out.push((i, INLINE_CODE.replace_all(line, "").into_owned()));
    }
    out
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(n) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(n);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(PartialEq)]
enum Resolved {
    External,
    Found,
    Missing,
}

struct Checker {
    root: PathBuf,
    findings: Vec<Finding>,
}

impl Checker {
    fn add(&mut self, path: &Path, line: usize, code: &'static str, message: impl Into<String>) {
        let rel = path.strip_prefix(&self.root).unwrap_or(path);
        self.findings.push(Finding {
            path: rel.display().to_string(),
            line,
            code,
            message: message.into(),
        });
    }

    fn resolve(&self, source: &Path, target: &str) -> Resolved {
        if SCHEME.is_match(target) || target.starts_with("//") {
            return Resolved::External;
        }
        let clean = percent_decode(target.split(['#', '?']).next().unwrap_or(""));
        if clean.is_empty() {
            return Resolved::Found;
        }
        let base = if clean.starts_with('/') {
            self.root.clone()
        } else {
            source.parent().unwrap_or(&self.root).to_path_buf()
        };
        let candidate = normalize(&base.join(clean.trim_start_matches('/')));
        if !candidate.starts_with(&self.root) {
            Resolved::External
        } else if candidate.exists() {
            Resolved::Found
        } else {
            Resolved::Missing
        }
    }

    fn frontmatter(&mut self, path: &Path, text: &str) -> Front {
        let front = split_frontmatter(text);
        if let Front::Bad(code, line, msg) = &front {
            self.add(path, *line, code, msg.clone());
        }
        front
    }

    fn run(&mut self) {
        if !self.root.join("index.md").is_file() {
            let root = self.root.clone();
            self.add(
                &root,
                0,
                "W125",
                "add a bundle-root index.md with okf_version (section 8.1)",
            );
        }
        for path in md_files(&self.root) {
            let Ok(text) = std::fs::read_to_string(&path) else {
                self.add(&path, 0, "E002", "not readable as UTF-8");
                continue;
            };
            let text = text.trim_start_matches('\u{feff}');
            match path.file_name().and_then(|n| n.to_str()) {
                Some("index.md") => self.check_index(&path, text),
                Some("log.md") => self.check_log(&path, text),
                _ => self.check_concept(&path, text),
            }
        }
        self.check_index_entries();
    }

    fn check_index(&mut self, path: &Path, text: &str) {
        if path.parent() != Some(self.root.as_path()) {
            if has_frontmatter(text) {
                self.add(
                    path,
                    1,
                    "E004",
                    "an index.md below the bundle root has no frontmatter (section 8)",
                );
            }
            return;
        }
        let meta = match self.frontmatter(path, text) {
            Front::Ok(m, ..) => m,
            Front::Absent => {
                self.add(
                    path,
                    1,
                    "W125",
                    "give the root index.md frontmatter with okf_version (section 8.1)",
                );
                return;
            }
            Front::Bad(..) => return,
        };
        match get(&meta, "okf_version") {
            v if blank(v) => self.add(
                path,
                1,
                "W125",
                "add okf_version to the root index.md (section 8.1)",
            ),
            Yaml::String(_) => {}
            _ => self.add(
                path,
                1,
                "W117",
                "quote okf_version as a string (section 8.1)",
            ),
        }
        if let Some(lic) = get(&meta, "license").as_str()
            && !SPDX.is_match(lic)
            && self.resolve(path, lic) == Resolved::Missing
        {
            self.add(path, 1, "W116", format!("license {lic:?} is not an SPDX expression or a file in the bundle (section 8.1)"));
        }
    }

    fn check_log(&mut self, path: &Path, text: &str) {
        if has_frontmatter(text) {
            self.add(path, 1, "E006", "log.md has no frontmatter (section 9)");
        }
        let mut prev: Option<String> = None;
        for (i, line) in text.lines().enumerate() {
            let Some(heading) = line.strip_prefix("## ").map(str::trim) else {
                continue;
            };
            if !DATE.is_match(heading) {
                self.add(
                    path,
                    i + 1,
                    "E005",
                    format!(
                        "a log.md date heading must be YYYY-MM-DD (section 9); found {heading:?}"
                    ),
                );
                continue;
            }
            if let Some(p) = &prev
                && heading > p.as_str()
            {
                self.add(
                    path,
                    i + 1,
                    "W118",
                    format!("log.md puts the newest date first (section 9); {heading} follows {p}"),
                );
            }
            prev = Some(heading.to_string());
        }
    }

    fn check_concept(&mut self, path: &Path, text: &str) {
        let (meta, body, body_line) = match self.frontmatter(path, text) {
            Front::Ok(m, b, l) => (m, b, l),
            Front::Absent => {
                self.add(
                    path,
                    1,
                    "W120",
                    "not a concept: the file has no frontmatter (section 3.2)",
                );
                return;
            }
            Front::Bad(..) => return,
        };
        let ty = get(&meta, "type").as_str().map(str::trim).unwrap_or("");
        if ty.is_empty() {
            self.add(
                path,
                1,
                "W120",
                "not a concept: the frontmatter has no non-empty type (section 3.2)",
            );
            return;
        }
        for key in ["type", "title", "description", "status"] {
            let v = get(&meta, key);
            if !matches!(v, Yaml::BadValue | Yaml::Null | Yaml::String(_)) {
                self.add(
                    path,
                    1,
                    "W117",
                    format!("quote {key}: it is not a string (section 4)"),
                );
            }
        }
        match get(&meta, "tags") {
            Yaml::String(s) if !s.trim().is_empty() => self.add(
                path,
                1,
                "W110",
                "write tags as a YAML list (sections 4.1 and 11.2)",
            ),
            Yaml::BadValue | Yaml::Null | Yaml::Array(_) | Yaml::String(_) => {}
            _ => self.add(
                path,
                1,
                "W110",
                "write tags as a YAML list of strings (section 4.1)",
            ),
        }
        let status = get(&meta, "status");
        if !blank(status) && !status.as_str().is_some_and(|s| STATUSES.contains(&s)) {
            self.add(
                path,
                1,
                "W105",
                "status is draft, stable, or deprecated (section 5.4)",
            );
        }
        let superseded = get(&meta, "superseded_by");
        if !blank(superseded) {
            if status.as_str() != Some("deprecated") {
                self.add(
                    path,
                    1,
                    "W123",
                    "superseded_by has a meaning only with status: deprecated (section 5.4)",
                );
            }
            self.check_path_field(path, "superseded_by", superseded);
        }
        self.check_generated(path, get(&meta, "generated"));
        for (i, ev) in as_list(get(&meta, "verified")).into_iter().enumerate() {
            let field = format!("verified[{i}]");
            if !matches!(ev, Yaml::Hash(_)) || blank(get(ev, "by")) || blank(get(ev, "at")) {
                self.add(
                    path,
                    1,
                    "W104",
                    format!("{field} needs by and at (section 5.2)"),
                );
                continue;
            }
            self.check_actor(path, &format!("{field}.by"), get(ev, "by"));
            if self.check_timestamp(path, &format!("{field}.at"), get(ev, "at")) == Some(true) {
                self.add(
                    path,
                    1,
                    "W122",
                    format!("write {field}.at as a date-time (section 5)"),
                );
            }
        }
        let ids = self.check_sources(path, &meta);
        let stale = get(&meta, "stale_after");
        if !blank(stale) && timestamp_ok(stale).is_none() {
            self.add(path, 1, "W101", "stale_after does not parse (section 5.5)");
        }
        let resource = get(&meta, "resource");
        if !blank(resource) {
            self.check_path_field(path, "resource", resource);
        }
        self.check_body(path, &body, body_line, &ids);
        if ty == "Attested Computation" {
            self.add(
                path,
                1,
                "W900",
                "Attested Computation contracts aren't checked here; port section 10 checks first",
            );
        }
    }

    fn check_generated(&mut self, path: &Path, g: &Yaml) {
        if blank(g) {
            return;
        }
        if !matches!(g, Yaml::Hash(_)) || blank(get(g, "by")) {
            self.add(
                path,
                1,
                "W102",
                "generated is a mapping with a by field (section 5.2)",
            );
            return;
        }
        self.check_actor(path, "generated.by", get(g, "by"));
        if !blank(get(g, "at"))
            && self.check_timestamp(path, "generated.at", get(g, "at")) == Some(true)
        {
            self.add(
                path,
                1,
                "W122",
                "write generated.at as a date-time (section 5)",
            );
        }
    }

    fn check_sources(&mut self, path: &Path, meta: &Yaml) -> HashSet<String> {
        let mut ids = HashSet::new();
        let shared = get(meta, "usage_window");
        if !blank(shared) {
            self.check_window(path, "usage_window", shared);
        }
        for (i, e) in as_list(get(meta, "sources")).into_iter().enumerate() {
            let field = format!("sources[{i}]");
            if !matches!(e, Yaml::Hash(_)) || blank(get(e, "resource")) {
                self.add(
                    path,
                    1,
                    "W106",
                    format!("{field} needs a resource (section 5.1)"),
                );
                continue;
            }
            let id = get(e, "id");
            if !blank(id) {
                let id = yaml_scalar(id);
                if !ids.insert(id.clone()) {
                    self.add(
                        path,
                        1,
                        "W107",
                        format!("{field}.id {id:?} is not unique (section 5.1)"),
                    );
                }
            }
            if !blank(get(e, "author")) {
                self.check_actor(path, &format!("{field}.author"), get(e, "author"));
            }
            if !blank(get(e, "last_modified")) {
                self.check_timestamp(
                    path,
                    &format!("{field}.last_modified"),
                    get(e, "last_modified"),
                );
            }
            if !blank(get(e, "usage_window")) {
                self.check_window(
                    path,
                    &format!("{field}.usage_window"),
                    get(e, "usage_window"),
                );
            }
            if !blank(get(e, "usage_count")) && blank(shared) && blank(get(e, "usage_window")) {
                self.add(
                    path,
                    1,
                    "W109",
                    format!("{field}.usage_count needs a usage_window (section 5.1)"),
                );
            }
            if let Some(r) = get(e, "resource").as_str()
                && !r.contains(char::is_whitespace)
            {
                self.check_path_field(path, &format!("{field}.resource"), get(e, "resource"));
            }
        }
        ids
    }

    fn check_window(&mut self, path: &Path, field: &str, w: &Yaml) {
        if !matches!(w, Yaml::Hash(_)) || blank(get(w, "from")) || blank(get(w, "to")) {
            self.add(
                path,
                1,
                "W101",
                format!("{field} is a {{ from, to }} mapping of timestamps (section 5.1)"),
            );
            return;
        }
        self.check_timestamp(path, &format!("{field}.from"), get(w, "from"));
        self.check_timestamp(path, &format!("{field}.to"), get(w, "to"));
    }

    fn check_body(&mut self, path: &Path, body: &str, body_line: usize, ids: &HashSet<String>) {
        let mut reported = HashSet::new();
        for (offset, line) in prose_lines(body) {
            let n = body_line + offset;
            for c in FOOTNOTE.captures_iter(&line) {
                let label = c[1].to_string();
                if !ids.contains(&label) && reported.insert(label.clone()) {
                    self.add(
                        path,
                        n,
                        "W108",
                        format!(
                            "footnote [^{label}] has no sources entry with that id (section 5.1)"
                        ),
                    );
                }
            }
            for c in LINK.captures_iter(&line) {
                let start = c.get(0).unwrap().start();
                if line[..start].ends_with('!') {
                    continue; // image
                }
                let target = &c[1];
                if !target.starts_with('#') && self.resolve(path, target) == Resolved::Missing {
                    self.add(
                        path,
                        n,
                        "W115",
                        format!("link target {target:?} is not in the bundle (section 6.1)"),
                    );
                }
            }
        }
    }

    fn check_actor(&mut self, path: &Path, field: &str, v: &Yaml) {
        if !v.as_str().is_some_and(|s| ACTOR.is_match(s)) {
            self.add(
                path,
                1,
                "W103",
                format!("{field} is an actor: <producer>/<version> or <scheme>:<id> (section 7)"),
            );
        }
    }

    /// Some(true) for date-only, Some(false) for date-time, None (and a finding) otherwise.
    fn check_timestamp(&mut self, path: &Path, field: &str, v: &Yaml) -> Option<bool> {
        let r = timestamp_ok(v);
        if r.is_none() {
            self.add(
                path,
                1,
                "W101",
                format!("{field} is an RFC 3339 date-time with an offset, or a date (section 5)"),
            );
        }
        r
    }

    fn check_path_field(&mut self, path: &Path, field: &str, v: &Yaml) {
        if let Some(s) = v.as_str()
            && self.resolve(path, s) == Resolved::Missing
        {
            self.add(
                path,
                1,
                "W116",
                format!("{field} {s:?} does not resolve to a file in the bundle (section 6.2)"),
            );
        }
    }

    /// Repo rule: each directory's index.md lists its concepts and subdirectories.
    fn check_index_entries(&mut self) {
        let mut dirs = vec![self.root.clone()];
        dirs.extend(dirs_under(&self.root));
        for dir in dirs {
            let mut want: Vec<String> = vec![];
            for p in read_dir_sorted(&dir) {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    if !md_files(&p).is_empty() {
                        want.push(format!("{name}/"));
                    }
                } else if name.ends_with(".md")
                    && name != "index.md"
                    && name != "log.md"
                    && is_concept(&p)
                {
                    want.push(name);
                }
            }
            if want.is_empty() {
                continue;
            }
            let index = dir.join("index.md");
            let text = std::fs::read_to_string(&index).unwrap_or_default();
            let have: HashSet<&str> = INDEX_LINK
                .captures_iter(&text)
                .map(|c| c.get(1).unwrap().as_str())
                .collect();
            for name in want {
                if !have.contains(name.as_str()) {
                    self.add(&index, 0, "R001", format!("missing an entry for {name}"));
                }
            }
        }
    }
}

fn yaml_scalar(v: &Yaml) -> String {
    match v {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

fn is_concept(p: &Path) -> bool {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    match split_frontmatter(&text) {
        Front::Ok(m, ..) => m["type"].as_str().is_some_and(|t| !t.trim().is_empty()),
        _ => false,
    }
}

fn read_dir_sorted(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn hidden(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

/// Non-hidden directories below `root`, not following symlinks.
fn dirs_under(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for p in read_dir_sorted(root) {
        if p.is_dir() && !p.is_symlink() && !hidden(&p) {
            out.push(p.clone());
            out.extend(dirs_under(&p));
        }
    }
    out
}

/// `.md` files under `root`, sorted, skipping hidden paths and symlinks.
fn md_files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for dir in std::iter::once(root.to_path_buf()).chain(dirs_under(root)) {
        for p in read_dir_sorted(&dir) {
            if p.is_file()
                && !p.is_symlink()
                && !hidden(&p)
                && p.extension().is_some_and(|e| e == "md")
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Check the bundle at `root`. An empty result means it passes.
pub fn check_bundle(root: &Path) -> Vec<Finding> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut c = Checker {
        root,
        findings: vec![],
    };
    c.run();
    c.findings
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str =
        "---\nokf_version: \"0.3\"\nlicense: Apache-2.0\n---\n# A\n\n* [A](a.md) - a\n";
    const A: &str = "---\ntype: Note\ngenerated: { by: \"agent:x\", at: \"2026-12-16T00:00:00Z\" }\nsources:\n  - id: s\n    resource: https://example.com\n---\nSee [b](a.md).[^s]\n\n[^s]: S\n";

    /// Codes found in a bundle built from (path, contents) pairs.
    fn codes(files: &[(&str, &str)]) -> Vec<&'static str> {
        let dir = tempfile::tempdir().unwrap();
        for (p, text) in files {
            let path = dir.path().join(p);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        check_bundle(dir.path())
            .into_iter()
            .map(|f| f.code)
            .collect()
    }

    fn with(extra: &[(&'static str, &'static str)]) -> Vec<&'static str> {
        let mut files = vec![("index.md", ROOT), ("a.md", A)];
        for (p, t) in extra {
            files.retain(|(q, _)| q != p);
            files.push((p, t));
        }
        codes(&files)
    }

    #[test]
    fn good_bundle_passes() {
        assert_eq!(with(&[]), Vec::<&str>::new());
    }

    #[test]
    fn each_rule_fires() {
        let cases: &[(&str, &str, &str)] = &[
            ("a.md", "---\ntype: Note\ntype: Again\n---\n", "E007"),
            ("a.md", "---\ntype: [\n---\n", "E002"),
            ("a.md", "no frontmatter\n", "W120"),
            ("a.md", "---\ntitle: T\n---\n", "W120"),
            ("a.md", "---\ntype: Note\ntitle: 3\n---\n", "W117"),
            ("a.md", "---\ntype: Note\ntags: a, b\n---\n", "W110"),
            ("a.md", "---\ntype: Note\nstatus: accepted\n---\n", "W105"),
            (
                "a.md",
                "---\ntype: Note\nsuperseded_by: a.md\n---\n",
                "W123",
            ),
            (
                "a.md",
                "---\ntype: Note\ngenerated: { at: \"2026-12-16T00:00:00Z\" }\n---\n",
                "W102",
            ),
            (
                "a.md",
                "---\ntype: Note\ngenerated: { by: \"has space\" }\n---\n",
                "W103",
            ),
            (
                "a.md",
                "---\ntype: Note\ngenerated: { by: \"agent:x\", at: \"2026-12-16\" }\n---\n",
                "W122",
            ),
            (
                "a.md",
                "---\ntype: Note\ngenerated: { by: \"agent:x\", at: \"2026-13-01T00:00:00Z\" }\n---\n",
                "W101",
            ),
            (
                "a.md",
                "---\ntype: Note\nverified: { by: \"human:x\" }\n---\n",
                "W104",
            ),
            (
                "a.md",
                "---\ntype: Note\nsources:\n  - id: s\n---\n",
                "W106",
            ),
            (
                "a.md",
                "---\ntype: Note\nsources:\n  - { id: s, resource: x.md }\n---\n",
                "W116",
            ),
            (
                "a.md",
                "---\ntype: Note\nsources:\n  - { id: s, resource: \"https://e\" }\n  - { id: s, resource: \"https://f\" }\n---\n",
                "W107",
            ),
            (
                "a.md",
                "---\ntype: Note\nsources:\n  - { resource: \"https://e\", usage_count: 3 }\n---\n",
                "W109",
            ),
            ("a.md", "---\ntype: Note\nstale_after: soon\n---\n", "W101"),
            ("a.md", "---\ntype: Note\n---\nClaim.[^nope]\n", "W108"),
            (
                "a.md",
                "---\ntype: Note\n---\nSee [x](missing.md).\n",
                "W115",
            ),
            ("a.md", "---\ntype: Attested Computation\n---\n", "W900"),
            ("index.md", "# A\n\n* [A](a.md) - a\n", "W125"),
            (
                "index.md",
                "---\nokf_version: 0.3\n---\n* [A](a.md) - a\n",
                "W117",
            ),
            (
                "index.md",
                "---\nokf_version: \"0.3\"\nlicense: not a license\n---\n* [A](a.md) - a\n",
                "W116",
            ),
            (
                "index.md",
                ROOT.replace("* [A](a.md) - a\n", "").leak(),
                "R001",
            ),
            ("sub/index.md", "---\nx: 1\n---\n", "E004"),
            ("sub/b.md", A, "R001"),
            ("log.md", "---\nx: 1\n---\n", "E006"),
            ("log.md", "# Log\n\n## Dec 16\n", "E005"),
            (
                "log.md",
                "# Log\n\n## 2026-01-01\n\n## 2026-02-01\n",
                "W118",
            ),
        ];
        for (path, text, code) in cases {
            let got = with(&[(path, text)]);
            assert!(
                got.contains(code),
                "{path} {text:?}: expected {code}, got {got:?}"
            );
        }
    }

    #[test]
    fn code_and_images_are_not_links() {
        let body = "---\ntype: Note\n---\n`[x](no.md)`\n\n```\n[x](no.md)\n```\n\n    [x](no.md)\n\n![img](no.png)\n";
        assert_eq!(with(&[("a.md", body)]), Vec::<&str>::new());
    }
}
