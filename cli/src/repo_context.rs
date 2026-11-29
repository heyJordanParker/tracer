//! Repo-wide scc metrics: one stored entry, refreshed for the files whose
//! stamps moved since it was written.
//!
//! The entry keeps every counted file's metrics beside the stamp it was
//! counted at. A call compares the stamps it holds against the tracked
//! files' current ones and hands scc only the paths that differ, so an edit
//! costs one scc run over one file instead of a walk over the repository.
//! scc reads its ignore files only when it walks, and counts a path it is
//! handed whether or not the walk would have. So a new path is tested
//! against the tracked ignore files here, with gitignore semantics, and
//! counted alone when the walk would count it. A change to an ignore file,
//! or to the scc binary itself, recounts the whole tree.

use crate::extraction::sharp;
use crate::{cache, memo, repo_files};
use anyhow::{Context, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::cell::Cell;
use std::process::Command;
use std::sync::{Arc, OnceLock};

const CACHE_KEY: &str = "repo_context_v6";
const SCC_ARGS: [&str; 7] = [
    "--format",
    "json",
    "--by-file",
    "--exclude-dir",
    ".tracer-cache",
    "--count-as",
    "sharp:C#",
];
const SHARP_LANGUAGE: &str = "PHP#";
/// The files scc reads while walking and never when handed paths, so a
/// change to one of them is a change to what the walk would count.
const IGNORE_FILES: [&str; 3] = [".sccignore", ".gitignore", ".ignore"];

fn is_ignore_file(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| IGNORE_FILES.contains(&name))
}

/// What the walk leaves out, read from the tracked ignore files. Each file
/// governs its own directory, and the deepest file that names a path
/// decides, which is how the walk itself reads them. Only files git lists
/// count: an untracked ignore file is one the next call sees as a new path.
struct WalkSkips {
    /// Deepest directory first, each with the directory it governs.
    matchers: Vec<(PathBuf, Gitignore)>,
}

impl WalkSkips {
    fn new(repo_root: &Path, tracked: &[String]) -> Self {
        let mut ignore_files: Vec<&String> =
            tracked.iter().filter(|path| is_ignore_file(path)).collect();
        ignore_files.sort_by_key(|path| std::cmp::Reverse(path.matches('/').count()));
        let matchers = ignore_files
            .into_iter()
            .filter_map(|path| {
                let directory = repo_root.join(Path::new(path).parent()?);
                let mut builder = GitignoreBuilder::new(&directory);
                if builder.add(repo_root.join(path)).is_some() {
                    return None;
                }
                Some((directory, builder.build().ok()?))
            })
            .collect();
        Self { matchers }
    }

    fn skips(&self, repo_root: &Path, path: &str) -> bool {
        let absolute = repo_root.join(path);
        self.matchers
            .iter()
            .filter(|(directory, _)| absolute.starts_with(directory))
            .find_map(|(_, matcher)| {
                let matched = matcher.matched_path_or_any_parents(&absolute, false);
                (!matched.is_none()).then(|| matched.is_ignore())
            })
            .unwrap_or(false)
    }
}
/// Paths handed to one scc invocation, well inside the argument limit.
const SCC_BATCH: usize = 256;

fn empty_payload() -> Payload {
    Payload::default()
}

fn executable_path(name: &str) -> Result<PathBuf> {
    for directory in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        let path = directory.join(name);
        if path
            .metadata()
            .map(|metadata| metadata.is_file() && metadata.mode() & 0o111 != 0)
            .unwrap_or(false)
        {
            return path
                .canonicalize()
                .with_context(|| format!("resolve {}", path.display()));
        }
    }
    anyhow::bail!("scc executable not found on PATH")
}

/// The scc binary's identity: its path, stat, and the arguments it is run
/// with. A replaced binary counts differently, so its rows are recounted.
fn executable_identity(executable: &Path) -> Result<String> {
    let metadata =
        fs::metadata(executable).with_context(|| format!("stat {}", executable.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(b"repo-context-executable-v6\0");
    hasher.update(executable.as_os_str().as_bytes());
    for value in [
        metadata.mode() as u64,
        metadata.len(),
        metadata.mtime() as u64,
        metadata.mtime_nsec() as u64,
        metadata.ctime() as u64,
        metadata.ctime_nsec() as u64,
        metadata.ino(),
    ] {
        hasher.update(value.to_le_bytes());
    }
    for argument in SCC_ARGS {
        hasher.update(argument.as_bytes());
        hasher.update(b"\0");
    }
    Ok(hex::encode(hasher.finalize()))
}

fn current_stamps(files: &repo_files::TrackedFiles) -> BTreeMap<String, repo_files::Stamp> {
    files
        .iter()
        .cloned()
        .zip(files.stamps.iter().cloned())
        .collect()
}

/// scc's per-file rows, keyed by repo-relative path: the whole repository
/// when `targets` is None, the named files otherwise.
fn scc_rows(
    repo_root: &Path,
    executable: &Path,
    targets: Option<&[&str]>,
) -> Result<BTreeMap<String, FileMetrics>> {
    let root_resolved = repo_root
        .canonicalize()
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let mut rows = BTreeMap::new();
    let batches: Vec<Vec<PathBuf>> = match targets {
        None => vec![vec![repo_root.to_path_buf()]],
        Some(paths) => paths
            .chunks(SCC_BATCH)
            .map(|chunk| chunk.iter().map(|path| repo_root.join(path)).collect())
            .collect(),
    };
    for batch in batches {
        let out = crate::process::output(Command::new(executable).args(SCC_ARGS).args(&batch)).context("start scc")?;
        if !out.status.success() {
            anyhow::bail!(
                "scc failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let languages: Vec<SccLanguage> =
            serde_json::from_slice(&out.stdout).context("parse scc output")?;
        for language in languages {
            for file in language.files {
                let relative = Path::new(&file.location)
                    .strip_prefix(&root_resolved)
                    .unwrap_or_else(|_| Path::new(&file.location))
                    .to_string_lossy()
                    .to_string();
                let (language, ccn) = if sharp::reads(&relative) {
                    (SHARP_LANGUAGE.to_string(), 0)
                } else {
                    (language.name.clone(), file.complexity)
                };
                rows.insert(
                    relative,
                    FileMetrics {
                        ccn,
                        loc: file.code,
                        lines: file.lines,
                        language,
                    },
                );
            }
        }
    }
    Ok(rows)
}

fn median_int(sorted: &[i64]) -> i64 {
    let n = sorted.len();
    if n == 0 {
        return 0;
    }
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        ((sorted[n / 2 - 1] + sorted[n / 2]) as f64 / 2.0) as i64
    }
}

pub fn counted(per_file: BTreeMap<String, FileMetrics>, complexity_of: Option<impl Fn(&str) -> Option<i64>>) -> Counts {
    let complexity: BTreeMap<String, i64> = per_file
        .iter()
        .filter_map(|(file, row)| {
            let known = complexity_of.as_ref()?(file).or_else(|| (!sharp::reads(file)).then_some(row.ccn))?;
            Some((file.clone(), known))
        })
        .collect();
    let mut sorted: Vec<i64> = complexity.values().copied().collect();
    sorted.sort_unstable();
    let summary = Summary {
        total_files: per_file.len() as i64,
        median_file_ccn: (!sorted.is_empty()).then(|| median_int(&sorted)),
        complexity_p95: (!sorted.is_empty()).then(|| sorted[(((sorted.len() as f64) * 0.95) as i64 - 1).max(0) as usize]),
    };
    let mut by_language: BTreeMap<&str, LanguageRow> = BTreeMap::new();
    for (file, row) in &per_file {
        let language = by_language.entry(row.language.as_str()).or_insert_with(|| LanguageRow {
            name: row.language.clone(),
            ..LanguageRow::default()
        });
        language.count += 1;
        language.code += row.loc;
        if let Some(known) = complexity.get(file) {
            *language.complexity.get_or_insert(0) += known;
        }
    }
    let languages = by_language.into_values().collect();
    Counts {
        per_file,
        complexity,
        languages,
        summary,
    }
}

fn load_or_compute(repo_root: &Path) -> Arc<Payload> {
    static MEMO: memo::Memo<Payload> = OnceLock::new();
    memo::get_or_build(&MEMO, repo_root, || load_or_compute_uncached(repo_root))
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Summary {
    pub total_files: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub median_file_ccn: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complexity_p95: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct FileMetrics {
    pub ccn: i64,
    pub loc: i64,
    /// Every line, as a file's `lines` fact counts them.
    pub lines: i64,
    pub language: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LanguageRow {
    pub name: String,
    pub count: i64,
    pub code: i64,
    pub complexity: Option<i64>,
}

impl LanguageRow {
    pub fn facts(&self) -> Value {
        let mut facts = serde_json::Map::new();
        facts.insert("files".into(), self.count.into());
        facts.insert("lines_of_code".into(), self.code.into());
        if let Some(complexity) = self.complexity {
            facts.insert("cyclomatic_complexity".into(), complexity.into());
        }
        Value::Object(facts)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Payload {
    pub(crate) available: bool,
    pub per_file: BTreeMap<String, FileMetrics>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub per_file: BTreeMap<String, FileMetrics>,
    pub complexity: BTreeMap<String, i64>,
    pub languages: Vec<LanguageRow>,
    pub summary: Summary,
}

/// The entry on disk: every counted file's metrics and the stamp it was
/// counted at, plus the identity of the scc that counted them.
#[derive(Default, Deserialize, Serialize)]
struct Stored {
    executable: String,
    per_file: BTreeMap<String, FileMetrics>,
    stamps: BTreeMap<String, repo_files::Stamp>,
}

#[derive(Deserialize)]
struct SccLanguage {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Files")]
    files: Vec<SccFile>,
}

#[derive(Deserialize)]
struct SccFile {
    #[serde(rename = "Complexity")]
    complexity: i64,
    #[serde(rename = "Code")]
    code: i64,
    #[serde(rename = "Lines")]
    lines: i64,
    #[serde(rename = "Location")]
    location: String,
}

/// What a call must recount to bring `stored` up to `current`.
enum Refresh {
    Nothing,
    Whole,
    Paths {
        changed: Vec<String>,
        removed: Vec<String>,
    },
}

fn refresh_for(
    stored: &Stored,
    identity: &str,
    current: &BTreeMap<String, repo_files::Stamp>,
    skipped: impl Fn(&str) -> bool,
) -> Refresh {
    if stored.executable != identity {
        return Refresh::Whole;
    }
    // Handed a path, scc counts it whether or not the walk would have. A
    // file the last walk counted is recounted by path; a path the walk saw
    // and left out stays left out; a path the walk has never seen is counted
    // by path unless the ignore files say the walk would skip it. An ignore
    // file's own change sends the whole tree back through the walk.
    let mut changed = Vec::new();
    let mut removed = Vec::new();
    let mut walk = false;
    for (path, stamp) in current {
        match stored.stamps.get(path) {
            Some(known) if known == stamp => {}
            Some(_) if is_ignore_file(path) => walk = true,
            Some(_) if stored.per_file.contains_key(path) => changed.push(path.clone()),
            Some(_) => {}
            None if is_ignore_file(path) => walk = true,
            None if skipped(path) => {}
            None => changed.push(path.clone()),
        }
    }
    for path in stored.stamps.keys() {
        if !current.contains_key(path) {
            if is_ignore_file(path) {
                walk = true;
            }
            removed.push(path.clone());
        }
    }
    if walk {
        return Refresh::Whole;
    }
    if changed.is_empty() && removed.is_empty() && stored.stamps.len() == current.len() {
        return Refresh::Nothing;
    }
    Refresh::Paths { changed, removed }
}


fn load_or_compute_uncached(repo_root: &Path) -> Payload {
    if !repo_root.join(".git").exists() {
        return empty_payload();
    }
    let executable = match executable_path("scc") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("Error: repo context unavailable: {error:#}");
            return empty_payload();
        }
    };
    let identity = match executable_identity(&executable) {
        Ok(identity) => identity,
        Err(error) => {
            eprintln!("Error: repo context unavailable: {error:#}");
            return empty_payload();
        }
    };
    let Some(files) = repo_files::tracked_files(repo_root, None) else {
        eprintln!("Error: repo context input scan failed: git file discovery unavailable");
        return empty_payload();
    };
    let index = ContextIndex {
        repo_root,
        skips: WalkSkips::new(repo_root, &files),
        current: current_stamps(&files),
        executable,
        identity,
        failed: Cell::new(false),
    };
    match cache::index(&index, repo_root).ready() {
        Some(stored) if !index.failed.get() => Payload {
            available: true,
            per_file: stored.per_file,
        },
        _ => empty_payload(),
    }
}

struct ContextIndex<'a> {
    repo_root: &'a Path,
    executable: PathBuf,
    identity: String,
    current: BTreeMap<String, repo_files::Stamp>,
    skips: WalkSkips,
    failed: Cell<bool>,
}

impl cache::Index for ContextIndex<'_> {
    type Stored = Stored;
    type Change = Refresh;

    fn key(&self) -> String {
        CACHE_KEY.to_string()
    }

    fn read(&self, bytes: &[u8]) -> Option<Stored> {
        serde_json::from_slice(bytes).ok()
    }

    fn change(&self, stored: Option<&Stored>) -> Option<Refresh> {
        let refresh = match stored {
            Some(stored) => refresh_for(stored, &self.identity, &self.current, |path| {
                self.skips.skips(self.repo_root, path)
            }),
            None => Refresh::Whole,
        };
        (!matches!(refresh, Refresh::Nothing)).then_some(refresh)
    }

    fn apply(&self, stored: Option<Stored>, change: Refresh) -> Option<Stored> {
        let counted = match (change, stored) {
            (Refresh::Paths { changed, removed }, Some(stored)) => {
                let mut per_file = stored.per_file;
                for path in changed.iter().chain(removed.iter()) {
                    per_file.remove(path);
                }
                let targets: Vec<&str> = changed.iter().map(String::as_str).collect();
                scc_rows(self.repo_root, &self.executable, Some(&targets)).map(|rows| {
                    per_file.extend(rows);
                    per_file
                })
            }
            _ => scc_rows(self.repo_root, &self.executable, None),
        };
        let per_file = counted.unwrap_or_else(|error| {
            eprintln!("Error: repo context unavailable: {error:#}");
            self.failed.set(true);
            BTreeMap::new()
        });
        Some(Stored {
            executable: self.identity.clone(),
            per_file,
            stamps: self.current.clone(),
        })
    }

    fn complete(&self, _stored: &Stored) -> bool {
        !self.failed.get()
    }
}

pub fn repo_context(summary: &Summary) -> Value {
    serde_json::to_value(summary).unwrap_or_else(|_| json!({}))
}

/// The `repo_context:` footer line for the repository holding `path`. With
/// a `delivery`, it is extra context shown once per agent context: `None`
/// when the agent was shown it as it is, and only the changed keys when it
/// changed. Without one, the whole line, for output where it is the answer.
pub fn footer(path: &Path, summary: &Summary, delivery: Option<&mut crate::session::Delivery>) -> Option<String> {
    let root = cache::worktree_root_for(path).unwrap_or_else(|| cache::display_root(path));
    let mut facts = serde_json::Map::new();
    facts.insert("files".into(), summary.total_files.into());
    if let (Some(median), Some(p95)) = (summary.median_file_ccn, summary.complexity_p95) {
        facts.insert("median_file_complexity".into(), median.into());
        facts.insert("complexity_p95".into(), p95.into());
    }
    let facts = Value::Object(facts);
    let shown = match delivery {
        None => facts,
        Some(delivery) => {
            let offered = json!({ "repo_context": facts });
            match delivery.offer(crate::session::Kind::RepoContext, &root.to_string_lossy(), &offered) {
                crate::session::Offer::New => facts,
                crate::session::Offer::Same => return None,
                crate::session::Offer::Changed(mut lines) => lines.remove("repo_context").unwrap_or(facts),
            }
        }
    };
    Some(format!("repo_context: {}", crate::yamlfmt::flow(&shown, false)))
}

pub fn metrics(repo_root: &Path) -> Arc<Payload> {
    load_or_compute(repo_root)
}

/// The counted files under `path`, each keyed by its path from the
/// repository root. Inside a repository they come
/// from the snapshot every call shares; outside one, scc walks `path` and
/// each file is keyed by its absolute path. Fails when scc can't count.
pub fn metrics_under(path: &Path) -> Result<BTreeMap<String, FileMetrics>> {
    let Some(root) = cache::worktree_root_for(path) else {
        let rows = scc_rows(path, &executable_path("scc")?, None)?;
        return Ok(rows.into_iter().map(|(file, row)| (path.join(file).to_string_lossy().into_owned(), row)).collect());
    };
    let payload = load_or_compute(&root);
    if !payload.available {
        anyhow::bail!("scc could not count {}", root.display());
    }
    let scope = path.strip_prefix(&root).ok().and_then(Path::to_str).unwrap_or_default();
    let under = |file: &str| scope.is_empty() || file == scope || file.strip_prefix(scope).is_some_and(|rest| rest.starts_with('/'));
    Ok(payload.per_file.iter().filter(|(file, _)| under(file)).map(|(file, row)| (file.clone(), row.clone())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_cache_shape_round_trips() {
        let summary = Summary {
            total_files: 2,
            median_file_ccn: Some(3),
            complexity_p95: Some(5),
        };

        let bytes = serde_json::to_vec(&summary).unwrap();

        assert_eq!(serde_json::from_slice::<Summary>(&bytes).unwrap(), summary);
    }

    #[test]
    fn file_metrics_cache_shape_round_trips() {
        let metrics = FileMetrics {
            ccn: 3,
            loc: 12,
            lines: 15,
            language: "Rust".to_string(),
        };

        let bytes = serde_json::to_vec(&metrics).unwrap();

        assert_eq!(
            serde_json::from_slice::<FileMetrics>(&bytes).unwrap(),
            metrics
        );
    }

    #[test]
    fn languages_and_summary_derive_from_the_rows() {
        let per_file = BTreeMap::from([
            (
                "a.rs".to_string(),
                FileMetrics {
                    ccn: 3,
                    loc: 12,
                    lines: 15,
                    language: "Rust".to_string(),
                },
            ),
            (
                "b.rs".to_string(),
                FileMetrics {
                    ccn: 5,
                    loc: 20,
                    lines: 24,
                    language: "Rust".to_string(),
                },
            ),
            (
                "c.py".to_string(),
                FileMetrics {
                    ccn: 1,
                    loc: 4,
                    lines: 4,
                    language: "Python".to_string(),
                },
            ),
        ]);

        let counts = counted(per_file, Some(|_: &str| None));

        assert_eq!(counts.summary.total_files, 3);
        assert_eq!(counts.summary.median_file_ccn, Some(3));
        assert_eq!(
            counts.languages,
            vec![
                LanguageRow {
                    name: "Python".to_string(),
                    count: 1,
                    code: 4,
                    complexity: Some(1),
                },
                LanguageRow {
                    name: "Rust".to_string(),
                    count: 2,
                    code: 32,
                    complexity: Some(8),
                },
            ]
        );
    }

    #[test]
    fn an_ignore_file_change_recounts_the_whole_tree() {
        let stamp = repo_files::Stamp {
            size: 1,
            mtime: 1,
            ctime: 1,
            inode: 1,
        };
        let stored = Stored {
            executable: "scc".to_string(),
            per_file: BTreeMap::from([(
                "u.py".to_string(),
                FileMetrics {
                    ccn: 0,
                    loc: 1,
                    lines: 1,
                    language: "Python".to_string(),
                },
            )]),
            stamps: BTreeMap::from([("u.py".to_string(), stamp.clone())]),
        };
        let mut current = stored.stamps.clone();
        current.insert(".sccignore".to_string(), stamp.clone());

        assert!(matches!(
            refresh_for(&stored, "scc", &current, |_| false),
            Refresh::Whole
        ));
        assert!(matches!(
            refresh_for(&stored, "scc", &stored.stamps, |_| false),
            Refresh::Nothing
        ));
        let mut edited = stored.stamps.clone();
        edited.insert("u.py".to_string(), repo_files::Stamp { size: 2, ..stamp });
        assert!(matches!(
            refresh_for(&stored, "scc", &edited, |_| false),
            Refresh::Paths { changed, removed } if changed == vec!["u.py".to_string()] && removed.is_empty()
        ));
    }

    #[test]
    fn a_new_path_is_counted_alone_unless_the_walk_would_skip_it() {
        let stamp = repo_files::Stamp {
            size: 1,
            mtime: 1,
            ctime: 1,
            inode: 1,
        };
        let stored = Stored {
            executable: "scc".to_string(),
            per_file: BTreeMap::new(),
            stamps: BTreeMap::from([("u.py".to_string(), stamp.clone())]),
        };
        let mut current = stored.stamps.clone();
        current.insert("vendor/v.py".to_string(), stamp.clone());
        current.insert("app/n.py".to_string(), stamp);

        let refresh = refresh_for(&stored, "scc", &current, |path| path.starts_with("vendor/"));

        assert!(matches!(
            refresh,
            Refresh::Paths { changed, removed } if changed == vec!["app/n.py".to_string()] && removed.is_empty()
        ));
    }

    #[test]
    fn the_deepest_tracked_ignore_file_decides_what_the_walk_skips() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::write(root.join(".ignore"), "vendor/\n*.min.js\n").unwrap();
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("assets/.sccignore"), "!*.min.js\n").unwrap();
        let tracked = vec![".ignore".to_string(), "assets/.sccignore".to_string()];

        let skips = WalkSkips::new(root, &tracked);

        assert!(skips.skips(root, "vendor/lib/v.py"));
        assert!(skips.skips(root, "app/a.min.js"));
        assert!(!skips.skips(root, "assets/a.min.js"));
        assert!(!skips.skips(root, "app/a.py"));
    }

    #[test]
    fn unchanged_counts_write_identical_cache_bytes() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join(".git")).unwrap();
        fs::write(directory.path().join("fixture.rs"), "fn fixture() {}\n").unwrap();
        let executable = executable_path("scc").unwrap();

        let first = scc_rows(directory.path(), &executable, None).unwrap();
        let first_value = serde_json::to_value(first).unwrap();
        cache::save(
            "file",
            "repo_context_fixture",
            &first_value,
            directory.path(),
        )
        .unwrap();
        let first_bytes = cache::load_bytes("file", "repo_context_fixture", directory.path()).unwrap();

        let second = scc_rows(directory.path(), &executable, None).unwrap();
        let second_value = serde_json::to_value(second).unwrap();
        cache::save(
            "file",
            "repo_context_fixture",
            &second_value,
            directory.path(),
        )
        .unwrap();
        let second_bytes = cache::load_bytes("file", "repo_context_fixture", directory.path()).unwrap();

        assert_eq!(second_bytes, first_bytes);
    }
}
