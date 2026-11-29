//! Per-file facts layer: per-file extraction + `file/` namespace owner.
//!
//! The CCN backend is always the tree-sitter AST walker.
//!
//! NO lite-facts shortcut: every file that appears in any listing gets
//! real parsed per-function CCN, real function count, real max CCN. `get`
//! always does the real extraction on cache miss.
//!
//! Cache-entry serialization order is fixed: path, language, loc, function_count,
//! cyclomatic_complexity_total, cyclomatic_complexity_max, rank, mtime_ns,
//! size_bytes, extraction  (extraction LAST).
//!
//! An entry holds only what its key determines. The key is
//! sha256(schema, contents, relpath), so the git fields — which move with HEAD
//! and with the working tree, never with the bytes — are not serialized here:
//! `git_activity` owns them, keys its own cache by HEAD, and every resolve
//! path joins them on through `with_git`. Storing them in this entry left a
//! committed file rendering `modified (N commits)` until its bytes changed.

use crate::cache;
use crate::ccn;
use crate::extraction::{self, Extraction, ExtractionResult};
use crate::git_activity::{self, GitActivity};
use crate::repo_files::Stamp;
use crate::{memo, repo_context};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileFacts {
    pub path: String,
    pub language: Option<String>,
    pub loc: i64,
    pub function_count: i64,
    pub cyclomatic_complexity_total: i64,
    pub cyclomatic_complexity_max: i64,
    pub rank: String,
    pub complexity_known: bool,
    pub functions: Vec<ccn::FunctionFact>,
    #[serde(skip)]
    pub last_modified: Option<String>,
    #[serde(skip)]
    pub last_author: Option<String>,
    #[serde(skip)]
    pub commits_30d: i64,
    #[serde(skip)]
    pub first_seen: Option<String>,
    #[serde(skip)]
    pub commit_count: i64,
    #[serde(skip)]
    pub commit_count_is_floor: bool,
    #[serde(skip)]
    pub rename_from: Option<String>,
    #[serde(skip)]
    pub working_state: Option<String>,
    #[serde(skip)]
    pub present_in: Vec<&'static str>,
    #[serde(skip)]
    pub last_subject: Option<String>,
    #[serde(skip)]
    pub top_author: Option<String>,
    #[serde(skip)]
    pub co_changed: Vec<(Arc<str>, i64)>,
    pub mtime_ns: i64,
    pub size_bytes: i64,
    pub extraction: Option<ExtractionResult>,
    /// Why the file's reader, `ctags` or `mago outline`, gave this content no
    /// declarations, when it failed. Stored so the same content is never
    /// retried and every answer names it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction_failure: Option<extraction::Failure>,
    /// `extraction::reader`: the `ctags` or `mago` the declarations came
    /// from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reader: Option<extraction::Reader>,
    /// The file's leading comment, `extraction::leading_comment`'s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading_comment: Option<String>,
}

/// Files resolved per `get_batch` call. The bulk resolver returns every
/// input's whole `FileFacts` — extraction included — in one map, so a caller
/// spanning thousands of files would hold every declaration and reference in
/// all of them at once. Chunking bounds that to the chunk; the maps the
/// resolver hoists are memoized per repo root, so the only per-chunk cost is
/// re-reading the mtime index.
///
/// This is the one bound on how much of a repository is resident at a time.
/// Every caller that can span a whole repository — search enrichment and the
/// relations index build — walks its inputs through it.
pub const RESOLVE_CHUNK: usize = 512;

impl FileFacts {
    /// All scalar fields, then `extraction` appended last.
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("FileFacts is serializable")
    }

    /// Stored facts of a file of `repo_root`, read back. Facts `ctags` or
    /// `mago` gave are a miss once a different build, or one where there was
    /// none, reads the file, so it extracts again. A stored failure is
    /// reported again, because the answer that uses these facts is thinner
    /// for it.
    fn from_bytes(bytes: &[u8], repo_root: &Path) -> Option<FileFacts> {
        let facts: FileFacts = serde_json::from_slice(bytes).ok()?;
        if !extraction::reader_holds(&repo_root.join(&facts.path), facts.reader.as_ref()) {
            return None;
        }
        if let Some(failure) = &facts.extraction_failure {
            extraction::report_failure(&facts.path, &failure.reason);
        }
        if facts.rank != rank(facts.cyclomatic_complexity_total) {
            return None;
        }
        if facts.functions.is_empty() {
            if facts.function_count != 0 || facts.cyclomatic_complexity_max != 0 {
                return None;
            }
        } else {
            let total: i64 = facts
                .functions
                .iter()
                .map(|function| function.cyclomatic_complexity)
                .sum();
            let max = facts
                .functions
                .iter()
                .map(|function| function.cyclomatic_complexity)
                .max()
                .unwrap_or(0);
            if facts.function_count != facts.functions.len() as i64
                || facts.cyclomatic_complexity_total != total
                || facts.cyclomatic_complexity_max != max
            {
                return None;
            }
        }
        Some(facts)
    }
}

/// The code facts of `bytes` as the file at `path`: the per-file entry they
/// key, else their revision entry, `cache::blob_key` of that key, else a
/// fresh extraction. A fresh one that `ctags` or `mago` read, a process
/// start each, is stored as the revision entry, which `cache::sweep` ages
/// out, because only the mtime index removes a per-file entry and it knows
/// only the working tree's files.
pub fn of_bytes(bytes: &[u8], path: &str, repo_root: &Path) -> FileFacts {
    let full = repo_root.join(path);
    let key = cache::file_hash_from_bytes(bytes, &full, repo_root);
    let blob = cache::blob_key(&key);
    let stored = |key: &str| {
        cache::load_bytes(cache::NAMESPACE_FILE, key, repo_root).and_then(|stored| FileFacts::from_bytes(&stored, repo_root))
    };
    let facts = stored(&key).or_else(|| stored(&blob)).unwrap_or_else(|| {
        let facts = extract_facts(&full, repo_root, bytes, None);
        if facts.reader.is_some() {
            let _ = cache::save(cache::NAMESPACE_FILE, &blob, &facts.to_json(), repo_root);
        }
        facts
    });
    if unread_sharp(&facts) {
        extraction::sharp::left_unread(repo_root);
    }
    facts
}

fn unread_sharp(facts: &FileFacts) -> bool {
    extraction::sharp::reads(&facts.path) && facts.reader.is_none()
}

pub fn extraction_of(bytes: &[u8], path: &str, repo_root: &Path) -> Option<crate::extraction::ExtractionResult> {
    of_bytes(bytes, path, repo_root).extraction
}

/// Join the git facts onto code facts. `git_activity` owns every one of them
/// and keys its cache by HEAD, so this runs on the cache-hit paths and on
/// fresh extraction alike. A path the map does not carry — no history, no
/// working-tree state, no deploy-branch presence — keeps the empty values,
/// which render as `no-history`.
fn with_git(mut facts: FileFacts, rel: &str, git_map: &HashMap<String, GitActivity>) -> FileFacts {
    let git = match git_map.get(rel) {
        Some(g) => g,
        None => return facts,
    };
    facts.last_modified = git.last_modified.clone();
    facts.last_author = git.last_author.clone();
    facts.commits_30d = git.commits_30d;
    facts.first_seen = git.first_seen.clone();
    facts.commit_count = git.commit_count;
    facts.commit_count_is_floor = git.commit_count_is_floor;
    facts.rename_from = git.rename_from.clone();
    facts.working_state = git.working_state.clone();
    facts.present_in = git.present_in.clone();
    facts.last_subject = git.last_subject.clone();
    facts.top_author = git.top_author.clone();
    facts.co_changed = git.co_changed.clone();
    facts
}

/// Complexity rank bucket (low / medium / high / critical) for a CCN total.
pub fn rank(complexity: i64) -> &'static str {
    if complexity < 10 {
        "low"
    } else if complexity < 30 {
        "medium"
    } else if complexity < 80 {
        "high"
    } else {
        "critical"
    }
}

/// CCN scalars from the per-function facts: total, max, and count.
fn ccn_scalars(functions: &[ccn::FunctionFact]) -> (i64, i64, i64) {
    let ccn_total: i64 = functions.iter().map(|f| f.cyclomatic_complexity).sum();
    let ccn_max: i64 = functions.iter().map(|f| f.cyclomatic_complexity).max().unwrap_or(0);
    (ccn_total, ccn_max, functions.len() as i64)
}

/// scc's count for a file whose code gives none of its own: its complexity
/// when it has no functions and is no `.sharp` file, whose one reader of
/// complexity is `mago`, and its language when nothing extracted it.
fn with_scc(facts: &mut FileFacts, scc_data: Option<&repo_context::FileMetrics>) {
    if extraction::sharp::reads(&facts.path) {
        facts.language = Some(extraction::sharp::EXTENSION.to_string());
        return;
    }
    if facts.functions.is_empty() {
        facts.cyclomatic_complexity_total = scc_data.map_or(0, |data| data.ccn);
        facts.rank = rank(facts.cyclomatic_complexity_total).to_string();
        facts.complexity_known |= scc_data.is_some();
    }
    if facts.language.is_none() {
        facts.language = scc_data.map(|data| data.language.clone());
    }
}

/// The file's lines as an editor numbers them: a file's `lines` is every
/// line in it, not the lines inside its functions.
fn line_count(source_bytes: &[u8]) -> i64 {
    let pieces = source_bytes.split(|byte| *byte == b'\n').count();
    (pieces - usize::from(source_bytes.is_empty() || source_bytes.ends_with(b"\n"))) as i64
}

fn requires_scc(functions: &[ccn::FunctionFact], extraction: &Option<ExtractionResult>) -> bool {
    functions.is_empty() || extraction.is_none()
}

/// Extract per-file code facts, with no git facts and no scc count. A file
/// no grammar parses takes `outlined`, its extraction already read, else
/// `extraction::extract_without_grammar`'s.
///
/// Single-parse: the CCN backend and the import/export extractor share ONE
/// `tree_sitter::Tree` when the grammars coincide (py/ts/php — the only
/// languages with both a CCN spec and an extractor), eliminating a second
/// parse of the dominant cost on those files. For CCN-only languages
/// (go/rust/...) extraction is None anyway, so there is no second parse to
/// eliminate.
fn extract_facts(
    path: &Path,
    repo_root: &Path,
    source_bytes: &[u8],
    outlined: Option<(Extraction, Option<Vec<ccn::FunctionFact>>)>,
) -> FileFacts {
    let relative = cache::relative_to_root(path, repo_root);
    let path_str = path.to_string_lossy().to_string();

    // One parse, shared. `ccn::lang_for_path` is the single source of truth
    // for the grammar; the extractor's grammar for py/ts/php is identical.
    let (functions, extraction, leading_comment): (Option<Vec<ccn::FunctionFact>>, Extraction, Option<String>) =
        match ccn::lang_for_path(&path_str) {
            Some((lang_name, language)) => {
                let mut parser = tree_sitter::Parser::new();
                if parser.set_language(&language).is_err() {
                    (None, Extraction::Unsupported, extraction::leading_comment(source_bytes, None))
                } else if let Some(tree) = parser.parse(source_bytes, None) {
                    let facts = ccn::facts_from_tree(&tree, source_bytes, lang_name);
                    // Reuse the tree for extraction whenever the extractor
                    // uses the same grammar `ccn::lang_for_path` resolved —
                    // every supported extension now shares its CCN grammar
                    // with its extractor, so this eliminates the second parse
                    // for all of them.
                    let extr = match extraction::extract_from_tree(&tree, source_bytes, &path_str) {
                        Some(result) => Extraction::Extracted(result),
                        // Not a shared-grammar ext: its own extractor, which
                        // is `ctags` for a grammar like Lua's.
                        None => extraction::extract(source_bytes, &path_str),
                    };
                    (Some(facts), extr, extraction::leading_comment(source_bytes, Some((&tree, lang_name))))
                } else {
                    (None, Extraction::Unsupported, extraction::leading_comment(source_bytes, None))
                }
            }
            None => {
                let (extraction, functions) =
                    outlined.unwrap_or_else(|| extraction::extract_without_grammar(source_bytes, &path_str));
                (functions, extraction, extraction::leading_comment(source_bytes, None))
            }
        };
    let (extraction, extraction_failure) = match extraction {
        Extraction::Extracted(result) => (Some(result), None),
        Extraction::Failed(reason) => (None, Some(reason)),
        Extraction::Unsupported => (None, None),
    };
    let temporary = extraction_failure.as_ref().is_some_and(|failure| failure.temporary);

    let complexity_known = functions.is_some();
    let functions = functions.unwrap_or_default();
    let (ccn_total, ccn_max, function_count) = ccn_scalars(&functions);
    let loc = line_count(source_bytes);

    let (mtime_ns, size_bytes) = match fs::metadata(path) {
        Ok(md) => (mtime_ns_of(&md), md.len() as i64),
        Err(_) => (0, 0),
    };

    FileFacts {
        path: relative,
        language: extraction.as_ref().map(|e| e.language.clone()),
        loc,
        function_count,
        cyclomatic_complexity_total: ccn_total,
        cyclomatic_complexity_max: ccn_max,
        rank: rank(ccn_total).to_string(),
        complexity_known,
        functions,
        mtime_ns,
        size_bytes,
        extraction,
        extraction_failure,
        reader: extraction::reader(path).filter(|_| !temporary),
        leading_comment,
        ..FileFacts::default()
    }
}

#[cfg(unix)]
fn mtime_ns_of(md: &fs::Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    md.mtime() as i64 * 1_000_000_000 + md.mtime_nsec() as i64
}
#[cfg(not(unix))]
fn mtime_ns_of(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

#[cfg(unix)]
fn stamp_of(md: &fs::Metadata) -> crate::repo_files::Stamp {
    use std::os::unix::fs::MetadataExt;
    crate::repo_files::Stamp {
        mtime: mtime_ns_of(md),
        size: md.len(),
        ctime: md.ctime() * 1_000_000_000 + md.ctime_nsec(),
        inode: md.ino(),
    }
}

#[cfg(not(unix))]
fn stamp_of(md: &fs::Metadata) -> crate::repo_files::Stamp {
    crate::repo_files::Stamp {
        mtime: mtime_ns_of(md),
        size: md.len(),
        ctime: md
            .created()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0),
        inode: 0,
    }
}

/// One index row: the stamp plus the content key it was written for.
///
/// Typed rather than a `serde_json::Value`, for the reason the relations
/// index and the git-activity map are: every row read as a `Value` is five
/// boxed nodes, so a 22,702-file index cost more to hold than the file it
/// came from. A missing field defaults to `-1` so a row written by an older
/// binary, which carries no `ctime_ns` or `inode`, can never match a real
/// stamp.
#[derive(Clone, Serialize, Deserialize)]
struct IndexEntry {
    #[serde(default = "absent")]
    mtime_ns: i64,
    #[serde(default = "absent")]
    size: i64,
    #[serde(default = "absent")]
    ctime_ns: i64,
    #[serde(default = "absent")]
    inode: i64,
    #[serde(default)]
    key: String,
}

fn absent() -> i64 {
    -1
}

fn stamp_entry(s: &crate::repo_files::Stamp, key: &str) -> IndexEntry {
    IndexEntry {
        mtime_ns: s.mtime,
        size: s.size as i64,
        ctime_ns: s.ctime,
        inode: s.inode as i64,
        key: key.to_string(),
    }
}

/// The entry's cache key when every stamp field matches, else None — the one
/// predicate all three read paths share, so none of them can drift into
/// comparing fewer fields than the others.
fn stamp_matches<'a>(entry: &'a IndexEntry, s: &crate::repo_files::Stamp) -> Option<&'a str> {
    if entry.mtime_ns == s.mtime
        && entry.size == s.size as i64
        && entry.ctime_ns == s.ctime
        && entry.inode == s.inode as i64
        && !entry.key.is_empty()
    {
        return Some(&entry.key);
    }
    None
}

/// Process-wide memo of the mtime index, keyed by repo root — the same memo
/// `git_activity::bulk_cached` and `repo_context::load_or_compute` keep for
/// the other two whole-repo maps this layer reads.
///
/// Without it, the index is the one bulk map still re-read and re-parsed per
/// file: `get` consults it on entry and `get_batch` loads it once, so a
/// command resolving N files one at a time paid N whole-index parses and, on
/// the content-hash path, N whole-index writes. That is the O(N²) storm
/// `get_batch`'s contract describes, and memoizing here removes it for every
/// caller rather than requiring each one to reach for the bulk resolver.
///
/// Writes go through `mtime_index_record` and `mtime_index_store`, which
/// update the memo in the same lock they write under, so a later read in the
/// same process never serves a superseded index.
type MtimeIndex = HashMap<String, IndexEntry>;

static MTIME_MEMO: memo::Memo<MtimeIndex> = OnceLock::new();

fn mtime_index_load(repo_root: &Path) -> Arc<MtimeIndex> {
    crate::timing::phase("freshness", || {
        memo::get_or_build(&MTIME_MEMO, repo_root, || {
            cache::index(&MtimeIndexEntry { repo_root }, repo_root).ready().unwrap_or_default()
        })
    })
}

/// Merge `updates` into the index on disk and make the result the memo's
/// current value, all under the index's cross-process lock.
///
/// The merge base is re-read from disk under the lock, never the memo: two
/// processes that each merged into the index they loaded at start overwrote
/// each other, and the loser's files read as moved again on the next call.
fn mtime_index_store(repo_root: &Path, updates: Vec<(String, Stamp, String)>) {
    if let Some(index) = cache::update(&MtimeIndexEntry { repo_root }, repo_root, updates) {
        memo::replace(&MTIME_MEMO, repo_root, index);
    }
}

struct MtimeIndexEntry<'a> {
    repo_root: &'a Path,
}

impl cache::Index for MtimeIndexEntry<'_> {
    type Stored = MtimeIndex;
    type Change = Vec<(String, Stamp, String)>;

    fn key(&self) -> String {
        "mtime_index_v2".to_string()
    }

    fn read(&self, bytes: &[u8]) -> Option<MtimeIndex> {
        serde_json::from_slice(bytes).ok()
    }

    fn change(&self, _stored: Option<&MtimeIndex>) -> Option<Self::Change> {
        None
    }

    /// The per-file entry a path's previous key named is removed, so the
    /// namespace holds one entry per file rather than one per version written.
    fn apply(&self, stored: Option<MtimeIndex>, updates: Self::Change) -> Option<MtimeIndex> {
        let mut index = stored.unwrap_or_default();
        for (rel, stamp, content_key) in updates {
            if let Some(previous) = index.insert(rel, stamp_entry(&stamp, &content_key)) {
                if previous.key != content_key && !previous.key.is_empty() {
                    cache::remove(cache::NAMESPACE_FILE, &previous.key, self.repo_root);
                }
            }
        }
        Some(index)
    }
}

/// Facts for one file — a batch of one.
///
/// The three-step resolve (stat fast path, content-hash entry, fresh
/// extraction) lives once, in `get_batch`. This path only differs in that its
/// caller hands over a path a person typed, so it canonicalizes first;
/// `get_batch`'s own inputs are already tracked paths under the root.
pub fn get(path: &Path, repo_root: &Path) -> Option<FileFacts> {
    crate::timing::phase("facts", || {
        let p = path.canonicalize().ok()?;
        if !p.is_file() {
            return None;
        }
        get_batch(&[p], repo_root).into_values().next()
    })
}

/// Bulk resolver — the ONLY correct path for directory/repo-wide commands
/// (`list`, `info <dir>`, `tree`, `context`, status/diff aggregation).
///
/// The defect this replaces: calling per-file `get()` in a loop made every
/// one of N files (a) re-load+parse the whole mtime index, (b) re-write the
/// whole mtime index + fsync, (c) rebuild the whole git-activity map, (d)
/// re-load the whole scc map — O(N²) parse + an O(N²) fsync write storm
/// (62s / pathological on a 3000-file repo). Bulk maps are hoisted once,
/// never rebuilt per-iteration (the loop hot-path ban in Claude.md).
///
/// Fix, with no lite-facts shortcut:
///   - git map, scc map, mtime index: loaded ONCE.
///   - in-memory mtime fast-path: unchanged files skip read+hash+extract.
///   - parallel extraction for true misses only.
///   - the mtime index is written ONCE at the end (no per-file rewrite,
///     no rayon write race), atomically via the existing cache::save.
///
/// Returns rel -> FileFacts for every readable input path, git facts joined:
/// the facts a command shows.
pub fn get_batch(paths: &[PathBuf], repo_root: &Path) -> HashMap<String, FileFacts> {
    crate::timing::phase("facts", || {
        let (resolved, _) = resolve(paths, repo_root, None);
        if resolved.iter().any(|(_, _, facts)| unread_sharp(facts)) {
            extraction::sharp::left_unread(repo_root);
        }
        let git_paths: Vec<String> = resolved.iter().map(|(_, git_rel, _)| git_rel.clone()).collect();
        let git_map = git_activity::for_paths(repo_root, &git_paths);
        resolved.into_iter().map(|(rel, git_rel, facts)| (rel, with_git(facts, &git_rel, &git_map))).collect()
    })
}

/// Each file's code facts and extraction without its git facts: what the
/// relations index and the resolver read, so neither walks git history.
pub fn extracted(paths: &[PathBuf], repo_root: &Path) -> HashMap<String, FileFacts> {
    crate::timing::phase("facts", || resolve(paths, repo_root, None).0.into_iter().map(|(rel, _, facts)| (rel, facts)).collect())
}

/// `extracted` that starts no extraction after `limit`, `None` when it left
/// a file out. What it extracted is stored, so the next call starts there.
pub fn extracted_within(paths: &[PathBuf], repo_root: &Path, limit: Option<Instant>) -> Option<HashMap<String, FileFacts>> {
    let (resolved, complete) = crate::timing::phase("facts", || resolve(paths, repo_root, limit));
    complete.then(|| resolved.into_iter().map(|(rel, _, facts)| (rel, facts)).collect())
}

/// One resolved path: `(rel, git_rel, facts)` and the mtime index entry it
/// writes, if any.
type Resolved = (String, String, FileFacts, Option<(String, Stamp, String)>);

/// Each readable path's code facts, as `(rel, git_rel, facts)`, and whether
/// `limit` left none out. The `.sharp` files no entry answers are outlined
/// from disk, one `mago` start per `RESOLVE_CHUNK`, and a file whose stamp
/// moved after its bytes were read is extracted from those bytes on its
/// own, so stored facts are always those of the bytes their key names.
fn resolve(paths: &[PathBuf], repo_root: &Path, limit: Option<Instant>) -> (Vec<(String, String, FileFacts)>, bool) {
    let cut = AtomicBool::new(false);
    let can_persist = cache::git_dir(repo_root).is_some();
    let scc: OnceLock<Arc<repo_context::Payload>> = OnceLock::new();
    let index = mtime_index_load(repo_root);

    #[derive(Clone)]
    struct Job {
        abs: PathBuf,
        rel: String,
        git_rel: String,
        stamp: Stamp,
    }
    let mut jobs: Vec<Job> = Vec::with_capacity(paths.len());
    for p in paths {
        // Resolve to (abs, rel) without a per-file `canonicalize()` syscall.
        // Batch inputs are tracked paths under `repo_root` (git-ls-files
        // results joined onto the root, or `repo_root.join(rel)` from command
        // code), so the absolute path and the repo-relative key follow
        // lexically. `fs::metadata` (one stat the loop already needs) both
        // confirms the file exists and supplies mtime + size; its `is_file`
        // replaces the canonicalize-time `a.is_file()` non-file filter.
        let (abs, rel) = resolve_under_root(p, repo_root);
        let md = match fs::metadata(&abs) {
            Ok(m) if m.is_file() => m,
            _ => continue,
        };
        let git_rel = abs
            .canonicalize()
            .ok()
            .and_then(|path| {
                path.strip_prefix(repo_root)
                    .ok()
                    .map(|path| path.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| rel.clone());
        jobs.push(Job {
            rel,
            git_rel,
            stamp: stamp_of(&md),
            abs,
        });
    }
    /// A job no stored entry answers: the bytes read and the key they make.
    struct Miss<'a> {
        job: &'a Job,
        data: Vec<u8>,
        key: String,
    }
    let past_limit = || limit.is_some_and(|limit| Instant::now() >= limit);
    // Parallel lookup. A stored entry answers a job as (rel, git_rel,
    // FileFacts, Option<new index entry>); every other job is a miss.
    let looked_up: Vec<Result<Resolved, Miss>> = jobs
        .par_iter()
        .filter_map(|j| {
            // (1) in-memory stat fast-path — no I/O beyond the cached
            // entry load when the stamp matches the once-loaded index.
            if let Some(k) = index.get(&j.rel).and_then(|e| stamp_matches(e, &j.stamp)) {
                if let Some(bytes) = cache::load_bytes(cache::NAMESPACE_FILE, k, repo_root) {
                    if let Some(f) = FileFacts::from_bytes(&bytes, repo_root) {
                        return Some(Ok((j.rel.clone(), j.git_rel.clone(), f, None)));
                    }
                }
            }
            // (2) content-hash cache hit.
            let data = fs::read(&j.abs).ok()?;
            let key = cache::file_hash_from_bytes(&data, &j.abs, repo_root);
            if let Some(bytes) = cache::load_bytes(cache::NAMESPACE_FILE, &key, repo_root) {
                if let Some(f) = FileFacts::from_bytes(&bytes, repo_root) {
                    return Some(Ok((j.rel.clone(), j.git_rel.clone(), f, Some((j.rel.clone(), j.stamp.clone(), key)))));
                }
            }
            Some(Err(Miss { job: j, data, key }))
        })
        .collect();
    let mut resolved: Vec<Resolved> = Vec::with_capacity(looked_up.len());
    let mut misses: Vec<Miss> = Vec::new();
    for found in looked_up {
        match found {
            Ok(stored) => resolved.push(stored),
            Err(miss) => misses.push(miss),
        }
    }
    let mut outlined: Vec<Option<(Extraction, Option<Vec<ccn::FunctionFact>>)>> = misses.iter().map(|_| None).collect();
    let sharp: Vec<usize> = (0..misses.len()).filter(|&at| extraction::sharp::reads(&misses[at].job.rel)).collect();
    for chunk in sharp.chunks(RESOLVE_CHUNK) {
        if past_limit() {
            break;
        }
        let paths: Vec<&str> = chunk.iter().map(|&at| misses[at].job.rel.as_str()).collect();
        let unchanged = |at: usize| {
            let job = misses[chunk[at]].job;
            fs::metadata(&job.abs).is_ok_and(|md| stamp_of(&md) == job.stamp)
        };
        for (&at, read) in chunk.iter().zip(extraction::sharp::extract_on_disk(repo_root, &paths, unchanged)) {
            outlined[at] = read;
        }
    }
    // (3) fresh real extraction (no lite-facts). A file whose code
    // gives no complexity of its own takes scc's, so only such a
    // file runs the whole-tree scc count.
    let extracted: Vec<Resolved> = misses
        .into_par_iter()
        .zip(outlined)
        .filter_map(|(Miss { job: j, data, key }, outlined)| {
            if outlined.is_none() && past_limit() {
                cut.store(true, Ordering::Relaxed);
                return None;
            }
            let mut facts = extract_facts(&j.abs, repo_root, &data, outlined);
            let mut storable = can_persist && !facts.extraction_failure.as_ref().is_some_and(|failure| failure.temporary);
            if requires_scc(&facts.functions, &facts.extraction) {
                let scc = scc.get_or_init(|| repo_context::metrics(repo_root));
                with_scc(&mut facts, scc.per_file.get(&j.git_rel));
                storable &= scc.available;
            }
            if !storable {
                return Some((j.rel.clone(), j.git_rel.clone(), facts, None));
            }
            let _ = cache::save(cache::NAMESPACE_FILE, &key, &facts.to_json(), repo_root);
            Some((j.rel.clone(), j.git_rel.clone(), facts, Some((j.rel.clone(), j.stamp.clone(), key))))
        })
        .collect();
    resolved.extend(extracted);

    // Merge index updates and persist ONCE (was the O(N²) fsync storm).
    let mut updates = Vec::new();
    let mut out = Vec::with_capacity(resolved.len());
    for (rel, git_rel, facts, upd) in resolved {
        updates.extend(upd);
        out.push((rel, git_rel, facts));
    }
    if !updates.is_empty() {
        mtime_index_store(repo_root, updates);
    }
    (out, !cut.into_inner())
}

/// Resolve a batch input path to `(absolute, repo-relative)` lexically — no
/// `canonicalize()` syscall. Batch inputs are tracked paths under
/// `repo_root`: an absolute path keeps its bytes and strips `repo_root` for
/// the rel key; a relative path is joined onto `repo_root` (the batch
/// resolver's paths are repo-relative). When the path is not under
/// `repo_root` the absolute path string is the rel key, matching the
/// long-standing `relative_to_root` fallback so out-of-root inputs behave
/// unchanged. The lexical strip uses `repo_root` as given; callers pass the
/// worktree root, which is already canonical from `worktree_root_for`.
pub(crate) fn resolve_under_root(p: &Path, repo_root: &Path) -> (PathBuf, String) {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        repo_root.join(p)
    };
    let rel = match abs.strip_prefix(repo_root) {
        Ok(r) => r.to_string_lossy().to_string(),
        Err(_) => abs.to_string_lossy().to_string(),
    };
    (abs, rel)
}

/// relpath -> file hash using stamps gathered by the shared listing.
///
/// `relations::load_and_update` has already paid for this metadata sweep in
/// `repo_files::tracked_files`; accepting those stamps keeps a warm relations
/// lookup to one repository-wide stat pass.
pub fn file_hashes_for_stamped(
    paths: &[PathBuf],
    stamps: &[Stamp],
    repo_root: &Path,
) -> std::collections::BTreeMap<String, String> {
    crate::timing::phase("freshness", || {
        file_hashes_for_stamped_inner(paths, stamps, repo_root)
    })
}

fn file_hashes_for_stamped_inner(
    paths: &[PathBuf],
    stamps: &[Stamp],
    repo_root: &Path,
) -> std::collections::BTreeMap<String, String> {
    let idx = mtime_index_load(repo_root);
    let mut out = std::collections::BTreeMap::new();
    let misses = paths
        .iter()
        .zip(stamps)
        .filter_map(|(path, stamp)| {
            let (path, rel) = resolve_under_root(path, repo_root);
            if let Some(key) = idx.get(&rel).and_then(|entry| stamp_matches(entry, stamp)) {
                out.insert(rel, key.to_string());
                None
            } else {
                Some((path, rel))
            }
        })
        .collect::<Vec<_>>();
    let hashed: Vec<(String, String)> = misses
        .par_iter()
        .filter_map(|(p, rel)| {
            cache::file_hash(p, repo_root)
                .ok()
                .map(|h| (rel.clone(), h))
        })
        .collect();
    for (rel, h) in hashed {
        out.insert(rel, h);
    }
    out
}
