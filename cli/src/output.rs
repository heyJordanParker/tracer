//! Central output for value-producing commands.
//!
//! This module owns two top-level steps:
//!
//! - `guard` runs *before* the command, so an invalid `--filter`/`--json`
//!   combination fails fast with no wasted work or stray human output.
//! - `Sink::emit` runs *after*, and is the single place that decides stdout:
//!   filtered jq results, the stable `jsonfmt` JSON, or nothing (the
//!   command already rendered its human text).
//!
//! A command reaches `Sink::emit` one of two ways, and they are the same
//! path, not two policies. `run_value` is for a command whose result is
//! naturally one `serde_json::Value`; `run_streamed` hands the command the
//! `Sink` so it can emit borrowed structures at the point they are alive,
//! without a `Value` tree in between. `run_value` is defined in terms of
//! `run_streamed`, so there is exactly one emit policy and one byte format
//! path for every command.
//!
//! Nothing is rendered to an intermediate `String`. `jsonfmt::write_pretty`
//! serializes straight into a buffered stdout, so a large result does not
//! exist a second time in memory just to be printed.
//!
//! `--filter` requires `--json` explicitly — it is never implied. Commands
//! with no JSON form (`doctor`, `cache build`, `cache clear`, `context`)
//! call `guard` with `as_json = false`, so `--filter` against them fails
//! with the same message.

use anyhow::{bail, Result};
use serde_json::Value;
use std::collections::HashSet;
use std::io::Write;
use std::sync::OnceLock;

/// The characters text output fits in: the longest Bash result Claude Code
/// shows whole. It saves anything longer to a file and shows the Agent a
/// 2,000-character preview. No flag changes it, so an agent never guesses
/// how much of an answer it needs.
pub const DEFAULT_BUDGET: usize = 30_000;

/// The length Claude Code measures text by: JavaScript's, in UTF-16 units.
pub fn width(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The longest prefix of `text` at most `room` wide, cut at a character.
pub fn clip(text: &str, room: usize) -> &str {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        used += c.len_utf16();
        if used > room {
            return &text[..at];
        }
    }
    text
}

static BUDGET: OnceLock<Option<usize>> = OnceLock::new();
static DIRECTORY: OnceLock<String> = OnceLock::new();

/// Trim text output to `DEFAULT_BUDGET`, once, or leave it untrimmed for
/// `--no-trim`.
pub fn set_trim(trim: bool) {
    let _ = BUDGET.set(trim.then_some(DEFAULT_BUDGET));
}

/// Record `-C <dir>` as typed, so every command this output names for the
/// agent to run next runs in the same repository from the agent's shell.
pub fn set_directory(dir: String) {
    let _ = DIRECTORY.set(dir);
}

/// `trace`, or `trace -C <dir>` when this call ran with `-C`: the head of
/// every follow-up command an output names.
pub fn trace_command() -> String {
    match DIRECTORY.get() {
        Some(dir) => format!("trace -C {}", crate::shell::quote(dir)),
        None => "trace".to_string(),
    }
}

thread_local! {
    static SHARE: std::cell::Cell<Option<(Option<usize>, usize)>> = const { std::cell::Cell::new(None) };
}

/// The characters text output fits in; `None` when unbounded.
pub fn budget() -> Option<usize> {
    let room = left_out_room();
    let (share, opened) = SHARE
        .with(std::cell::Cell::get)
        .unwrap_or_else(|| (BUDGET.get().copied().unwrap_or(Some(DEFAULT_BUDGET)), 0));
    share.map(|share| share.saturating_sub(room.saturating_sub(opened)))
}

pub fn within<T>(share: Option<usize>, run: impl FnOnce() -> T) -> T {
    let before = SHARE.with(|cell| cell.replace(Some((share, left_out_room()))));
    let out = run();
    SHARE.with(|cell| cell.set(before));
    out
}

/// One file's entry in a listing of many, its texts from most to least
/// detail; the last is the least any entry is ever cut to.
pub struct Entry {
    /// Higher ranks keep their detail longest.
    pub rank: i64,
    pub levels: Vec<String>,
}

/// Each entry at the most detail the budget allows beside `fixed` other
/// characters. Detail is cut, never coverage: the lowest-ranked entry is cut
/// down one level at a time to its last, then the next lowest, so the
/// highest-ranked entries keep their detail longest and every entry keeps at
/// least its last level. Returns each entry's chosen level and its text in
/// input order, and how many were trimmed.
pub fn fit(entries: &[Entry], fixed: usize) -> (Vec<(usize, &str)>, usize) {
    let mut level = vec![0usize; entries.len()];
    if let Some(budget) = budget() {
        let mut size = fixed + entries.iter().map(|entry| width(&entry.levels[0]) + 1).sum::<usize>();
        let mut by_rank: Vec<usize> = (0..entries.len()).collect();
        by_rank.sort_by_key(|&index| entries[index].rank);
        'entries: for index in by_rank {
            let levels = &entries[index].levels;
            while level[index] + 1 < levels.len() {
                if size <= budget {
                    break 'entries;
                }
                size = size - width(&levels[level[index]]) + width(&levels[level[index] + 1]);
                level[index] += 1;
            }
        }
    }
    let trimmed = level.iter().filter(|&&at| at > 0).count();
    let chosen = entries
        .iter()
        .zip(level)
        .map(|(entry, at)| (at, entry.levels[at].as_str()))
        .collect();
    (chosen, trimmed)
}

/// A fitted listing: its lines, how many entries were trimmed, and the
/// level each entry printed at, in input order. An entry folded into its
/// directory's line printed below every level it has.
pub struct Fitted {
    pub texts: Vec<String>,
    pub trimmed: usize,
    pub levels: Vec<usize>,
}

/// `fit` for a listing with one entry per path, in the same order; a path
/// ending in `/` is a directory. When even every bare path overruns the
/// budget, the names go one line per directory, `dir/: a.php, b.php`, past
/// that each directory with its counts, so the listing still says where every
/// entry is, and past that the first directories with their counts while the
/// budget holds, then how many directories are left.
pub fn fit_listing(entries: &[Entry], paths: &[&str], fixed: usize) -> Fitted {
    let (chosen, trimmed) = fit(entries, fixed);
    let levels: Vec<usize> = chosen.iter().map(|(level, _)| *level).collect();
    let size = |lines: &[String]| fixed + lines.iter().map(|line| width(line) + 1).sum::<usize>();
    let texts: Vec<String> = chosen.into_iter().map(|(_, text)| text.to_string()).collect();
    let Some(budget) = budget().filter(|&budget| size(&texts) > budget) else {
        return Fitted { texts, trimmed, levels };
    };
    let folded = |texts: Vec<String>| Fitted { texts, trimmed: entries.len(), levels: vec![usize::MAX; entries.len()] };
    let mut directories: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for path in paths {
        let (directory, name) = match path.trim_end_matches('/').rfind('/') {
            Some(slash) => (&path[..slash], &path[slash + 1..]),
            None => (".", *path),
        };
        let index = *at.entry(directory).or_insert_with(|| {
            directories.push((directory, Vec::new()));
            directories.len() - 1
        });
        directories[index].1.push(name);
    }
    let names: Vec<String> = directories
        .iter()
        .map(|(directory, names)| format!("{directory}/: {}", names.join(", ")))
        .collect();
    if size(&names) <= budget {
        return folded(names);
    }
    let counts: Vec<String> = directories
        .iter()
        .map(|(directory, names)| {
            let folders = names.iter().filter(|name| name.ends_with('/')).count();
            let kinds: Vec<String> = [(folders, "directory", "directories"), (names.len() - folders, "file", "files")]
                .into_iter()
                .filter(|(n, _, _)| *n > 0)
                .map(|(n, one, many)| counted(n, one, many))
                .collect();
            format!("{directory}/: {}", kinds.join(", "))
        })
        .collect();
    if size(&counts) <= budget {
        return folded(counts);
    }
    let more = |left: usize| format!("… {left} more {}", if left == 1 { "directory" } else { "directories" });
    let mut used = fixed + width(&more(counts.len())) + 1;
    let mut kept: Vec<String> = counts
        .iter()
        .take_while(|line| {
            used += width(line) + 1;
            used <= budget
        })
        .cloned()
        .collect();
    kept.push(more(counts.len() - kept.len()));
    folded(kept)
}

/// `n` and its noun, singular for one.
pub fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The last line of an output the budget trimmed: what was trimmed, and the
/// command that returns it untrimmed.
pub fn trimmed_line(trimmed: usize, of: usize, unit: &str) -> String {
    format!("[{trimmed} of {of} {unit} trimmed to fit — untrimmed: {} --no-trim]", this_command())
}

pub fn closing_room(of: usize, unit: &str) -> usize {
    width(&trimmed_line(of, of, unit)) + 1
}

/// What a symbol command says when the repository it searched declares no
/// such symbol: which repository that was, and how to name another, because
/// a call started outside the target repository reads as "this does not exist".
pub fn not_declared(symbol: &str, repo_root: &std::path::Path) -> String {
    format!(
        "Symbol '{symbol}' not declared anywhere in {}. Name another repository with trace -C <repository>, or find where the word appears with `trace grep -w {}`.",
        repo_root.display(),
        crate::shell::quote(symbol)
    )
}

pub fn property_has_readers(symbol: &str) -> String {
    format!(
        "a property has readers, not callers; tracer does not extract reads, so `trace grep -w {}` finds where it is read.",
        crate::shell::quote(symbol.rsplit([':', '.', '\\']).next().unwrap_or(symbol))
    )
}

static COMMAND: OnceLock<String> = OnceLock::new();

/// Name the `trace` command that answers this call untrimmed, for a call the
/// agent did not type: `trace hook` names the command for the tool it
/// enriches.
pub fn set_command(command: String) {
    let _ = COMMAND.set(command);
}

/// This invocation as a shell command.
pub fn this_command() -> String {
    if let Some(command) = COMMAND.get() {
        return command.clone();
    }
    std::iter::once("trace".to_string())
        .chain(std::env::args().skip(1).map(|argument| crate::shell::quote(&argument)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The one document shape. Every `--json` result carries the same four
/// slots, so an agent learns one shape instead of nine names for "the rows"
/// and ten for "how many", and a `--filter` that projects rows can never
/// reach the enrichment — it lives outside them.
///
///   query    what was asked
///   context  the enrichment, keyed so a row projection cannot take it
///   results  the rows
///   counts   how many
pub fn document(query: Value, context: Value, results: Value, counts: Value) -> Value {
    serde_json::json!({
        "query": query,
        "context": context,
        "results": results,
        "counts": counts,
    })
}

/// Validate the `--filter`/`--json` combination before the command runs.
/// `--filter` operates on JSON, so it requires `--json`.
pub fn guard(as_json: bool, filter: Option<&str>) -> Result<()> {
    if filter.is_some() && !as_json {
        bail!("--filter requires --json, because it runs on the JSON answer: add --json to the command");
    }
    Ok(())
}

/// Top-level lifecycle for a command that emits its own document: validate
/// the `--filter`/`--json` combination, then run the command with the sink
/// it emits through. The guard runs first, so a misuse fails fast with no
/// stray output. A JSON document is whole, so it waits for every index;
/// text output ends with the notices of what the command left out.
pub fn run_streamed(
    as_json: bool,
    filter: Option<&str>,
    command: impl FnOnce(&Sink) -> Result<()>,
) -> Result<()> {
    guard(as_json, filter)?;
    let sink = Sink { as_json, filter };
    if as_json {
        crate::process::whole();
        return command(&sink);
    }
    command(&sink)?;
    let mut delivery = crate::session::Delivery::default();
    print!("{}", left_out(&mut delivery));
    std::io::stdout().flush()?;
    delivery.commit();
    Ok(())
}

/// The inline trim marker of a cut file or doc. It sits in the content
/// stream itself, at the end, so an agent reading top-to-bottom reaches it
/// and no consumer can drop it.
pub fn trim_marker(file: &str, flags: &str, last_line: usize, selection_end: usize, total_lines: usize) -> String {
    // A path carrying whitespace has to survive being pasted into a shell.
    let quoted = if file.contains(char::is_whitespace) {
        format!("'{}'", file.replace('\'', r"'\''"))
    } else {
        file.to_string()
    };
    let trace = trace_command();
    // The selection's last line was reached, so the trim cut that line.
    if last_line >= selection_end {
        return format!("\n[trimmed at L{last_line} of {total_lines} — untrimmed: {trace} read {quoted} --no-trim{flags}]\n");
    }
    format!(
        "\n[trimmed at L{last_line} of {total_lines} — continue: {trace} read {quoted} --lines {}:{}{flags}]\n",
        last_line + 1,
        selection_end
    )
}

/// The notices of what this call left out, each once per agent context: the
/// `IndexState` of each repository it left relations out of, naming `trace
/// cache build`, which finishes the index for an agent that only ever sees
/// hooks, and the `ReaderState` of each repository whose `.sharp` files it
/// showed unread, naming how to install `mago`.
pub fn left_out(delivery: &mut crate::session::Delivery) -> String {
    notices()
        .into_iter()
        .filter_map(|(kind, root, line)| {
            let offer = delivery.offer(kind, &root.to_string_lossy(), &serde_json::json!(line));
            (!matches!(offer, crate::session::Offer::Same)).then_some(line)
        })
        .collect()
}

fn notices() -> Vec<(crate::session::Kind, std::path::PathBuf, String)> {
    let relations = crate::relations::left_out_roots().into_iter().map(|root| {
        let line = crate::relations::notice(&root);
        (crate::session::Kind::IndexState, root, line)
    });
    let sharp = crate::extraction::sharp::unread_roots().into_iter().filter_map(|root| {
        let line = crate::extraction::sharp::notice(&root)?;
        Some((crate::session::Kind::ReaderState, root, line))
    });
    relations.chain(sharp).collect()
}

fn left_out_room() -> usize {
    notices().iter().map(|(_, _, line)| width(line)).sum()
}

/// The lifecycle for a command whose result is one `Value`. `Value` is
/// `Serialize` like any other document, so this is `run_streamed` with the
/// command's return value handed straight to the same sink — not a second
/// way to emit.
pub fn run_value(
    as_json: bool,
    filter: Option<&str>,
    command: impl FnOnce() -> Result<Value>,
) -> Result<()> {
    run_streamed(as_json, filter, |sink| sink.emit(&command()?))
}

/// Wrap the agent's jq program so its output arrives beside the document's
/// `context` slot instead of in place of it.
///
/// The whole point of tracer is that a repository fact never reaches an agent
/// stripped of its context, and `--filter '.results'` is the one flag that
/// could strip it: in the recorded transcripts, 598 of 632 `grep --filter`
/// expressions projected rows and dropped the enrichment with them. Composing
/// the program instead of post-processing its output keeps this to one jaq
/// parse of the document, which on a 60,000-match search is the run's
/// dominant cost.
fn keeping_context(program: &str) -> String {
    // A jq program is a stream, so its outputs are collected into one array.
    // A program that produced exactly one value is unwrapped again, so
    // `--filter '.results'` reads as the rows themselves rather than a list
    // holding the rows, while `--filter '.results[]'` still reads as a list.
    format!(
        "{{\"context\": .context, \"results\": ([{program}] | if length == 1 then .[0] else . end)}}"
    )
}

/// Keep the enrichment of only the files the filtered result names, and of
/// the directories that hold them: `.counts` carries no file's context,
/// `.results[0]` carries its own file's. This runs on the parsed result, not
/// inside the jq program: collecting every string of a 111,062-row result in
/// jq added 1.4 CPU-seconds.
fn narrow_context(output: &mut Value) {
    for (slot, holders) in [("/context/files", false), ("/context/directories", true)] {
        let Some(keys) = output.pointer(slot).and_then(Value::as_object) else {
            continue;
        };
        let mut unnamed: HashSet<String> = keys.keys().cloned().collect();
        if let Some(results) = output.get("results") {
            forget_named(results, &mut unnamed, holders);
        }
        if let Some(keys) = output.pointer_mut(slot).and_then(Value::as_object_mut) {
            keys.retain(|path, _| !unnamed.contains(path));
        }
    }
}

fn forget_named(value: &Value, unnamed: &mut HashSet<String>, holders: bool) {
    if unnamed.is_empty() {
        return;
    }
    match value {
        Value::String(text) => {
            unnamed.remove(text);
            if holders {
                for (slash, _) in text.match_indices('/') {
                    unnamed.remove(&text[..=slash]);
                }
                if !text.contains('/') {
                    unnamed.remove("./");
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| forget_named(item, unnamed, holders)),
        Value::Object(map) => map.values().for_each(|item| forget_named(item, unnamed, holders)),
        _ => {}
    }
}

pub struct Sink<'a> {
    as_json: bool,
    filter: Option<&'a str>,
}

impl Sink<'_> {
    /// The one place stdout is decided. Nothing here holds the document a
    /// second time: it is serialized once, straight into the writer, whether
    /// that writer is stdout or the buffer jaq parses.
    pub fn emit<T: serde::Serialize + ?Sized>(&self, document: &T) -> Result<()> {
        if !self.as_json {
            return Ok(());
        }
        let stdout = std::io::stdout();
        let mut w = std::io::BufWriter::with_capacity(64 * 1024, stdout.lock());
        let Some(program) = self.filter else {
            crate::jsonfmt::write_pretty(&mut w, document)?;
            w.write_all(b"\n")?;
            return Ok(w.flush()?);
        };
        // jaq builds its own tree from these bytes. Handing `filter::apply` a
        // `serde_json::Value` instead would build a whole second tree of the
        // document that nothing reads — on a large result, the biggest
        // allocation in the run.
        let mut json = Vec::new();
        crate::jsonfmt::write_pretty(&mut json, document)?;
        let results = crate::filter::apply(&json, &keeping_context(program))?;
        drop(json);
        for mut result in results {
            narrow_context(&mut result);
            crate::jsonfmt::write_pretty(&mut w, &result)?;
            w.write_all(b"\n")?;
        }
        Ok(w.flush()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One entry per path, its facts first and its bare path last.
    fn listing(paths: &[String]) -> Vec<Entry> {
        paths.iter().map(|path| Entry { rank: 0, levels: vec![format!("{path}  {{lines: 1}}"), path.clone()] }).collect()
    }

    fn fitted(paths: &[String], budget: usize) -> Fitted {
        let named: Vec<&str> = paths.iter().map(String::as_str).collect();
        within(Some(budget), || fit_listing(&listing(paths), &named, 0))
    }

    fn eighty_files() -> Vec<String> {
        ["alpha", "beta"].iter().flat_map(|directory| (0..40).map(move |index| format!("src/{directory}/module_{index:02}.py"))).collect()
    }

    #[test]
    fn a_listing_whose_bare_paths_overrun_names_every_file_one_line_per_directory() {
        let listed = fitted(&eighty_files(), 1600);
        assert_eq!(listed.texts.len(), 2, "{:?}", listed.texts);
        for (line, directory) in listed.texts.iter().zip(["alpha", "beta"]) {
            assert!(line.starts_with(&format!("src/{directory}/: ")), "{line}");
            assert_eq!(line.matches("module_").count(), 40, "{line}");
        }
        assert_eq!(listed.trimmed, 80);
    }

    #[test]
    fn a_listing_whose_names_overrun_counts_each_directory() {
        let listed = fitted(&eighty_files(), 400);
        assert_eq!(listed.texts, vec!["src/alpha/: 40 files", "src/beta/: 40 files"]);
    }

    #[test]
    fn a_listing_of_more_directories_than_the_budget_holds_names_how_many_are_left() {
        let paths: Vec<String> = (0..60).flat_map(|directory| (0..2).map(move |index| format!("src/directory_{directory:02}/module_{index}.py"))).collect();
        let listed = fitted(&paths, 500);
        let size: usize = listed.texts.iter().map(|line| width(line) + 1).sum();
        assert!(size <= 500, "{size}: {:?}", listed.texts);
        assert_eq!(listed.texts[0], "src/directory_00/: 2 files");
        let last = listed.texts.last().unwrap();
        assert!(last.starts_with("… ") && last.ends_with(" more directories"), "{last}");
    }

    #[test]
    fn untrimmed_output_keeps_every_entry_at_its_most_detail() {
        let listed = within(None, || fit_listing(&listing(&eighty_files()), &eighty_files().iter().map(String::as_str).collect::<Vec<_>>(), 0));
        assert_eq!(listed.trimmed, 0);
        assert!(listed.texts.iter().all(|line| line.ends_with("{lines: 1}")));
    }
}
