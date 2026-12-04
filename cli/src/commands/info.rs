//! `trace info` — complexity structure + architectural overview.
//! The per-function table is AST-derived; `nloc` is the line span.
//! Emits a function complexity profile plus architecture context.

use crate::session::Delivery;
use crate::summary::Facts;
use crate::{cache, file_facts, relations, repo_context, summary, surface};
use anyhow::Result;
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// A file's info and the facts its front matter shows.
fn file_info(path: &Path) -> (Value, Option<Facts>) {
    let repo_root = cache::worktree_root_for(path).unwrap_or_else(|| cache::display_root(path));
    let facts = file_facts::get(path, &repo_root);

    let functions = facts
        .as_ref()
        .map(|facts| facts.functions.as_slice())
        .unwrap_or_default();
    let fn_json: Vec<Value> = functions
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "cyclomatic_complexity": f.cyclomatic_complexity,
                "nloc": f.nloc,
                "start_line": f.start_line,
                "end_line": f.start_line + f.nloc - 1,
            })
        })
        .collect();

    let measured = facts.as_ref().filter(|facts| facts.complexity_known);

    let leading = facts.as_ref().and_then(|facts| facts.leading_comment.clone());
    let relative = cache::relative_to_root(path, &repo_root);
    let index = relations::get(&repo_root);
    let graph = index.module_counts(&relative);
    let callers = crate::digest::top_callers(&index, &relative, Some(&repo_root), 10);
    let deps = crate::digest::immediate_dependencies(&index, &relative, 15);

    // The front matter every file command shows, plus what `info` adds: the
    // language, the function count, and the most complex function's score.
    // Outside any git repository there is no git to describe, but the
    // complexity is still `info`'s answer.
    let in_repository = cache::worktree_root_for(path).is_some();
    let shown_facts = facts.as_ref().map(|facts| Facts::of(facts, graph.as_ref()));
    let mut front_matter = shown_facts
        .as_ref()
        .map(|shown_facts| {
            let mut map = shown_facts.to_map();
            if !in_repository {
                map.remove("git");
            }
            map
        })
        .unwrap_or_else(|| {
            let mut map = serde_json::Map::new();
            map.insert("file".into(), relative.clone().into());
            map
        });
    if let Some(language) = facts.as_ref().and_then(|f| f.language.clone()) {
        front_matter.insert("language".into(), language.into());
    }
    if let Some(measured) = measured {
        front_matter.insert("functions".into(), measured.function_count.into());
        front_matter.insert("max_function_complexity".into(), measured.cyclomatic_complexity_max.into());
    }
    if let Some(doc) = crate::digest::nearest_doc(path, &repo_root) {
        front_matter.insert("nearest_doc".into(), doc.into());
    }

    let mut info = json!({
        "file": path.to_string_lossy(),
        "facts": front_matter,
        "functions": fn_json,
        "leading_comment": leading,
        "top_callers": callers,
        "dependencies": deps,
        "surface": facts.as_ref().map(|facts| surface::rows(facts, None)).unwrap_or_default(),
    });
    if let Some(measured) = measured {
        info["function_count"] = measured.function_count.into();
    }
    (info, shown_facts)
}

fn dir_info(path: &Path) -> Value {
    let base = cache::absolutize(path);
    let repo_root = cache::worktree_root_for(&base).unwrap_or_else(|| cache::display_root(&base));
    let tracked =
        crate::repo_files::tracked_files(&repo_root, (base != repo_root).then_some(base.as_path()));

    let mut files: Vec<Value> = vec![];
    let mut total_count = 0i64;

    let push_facts =
        |under_base: String, full: &Path, f: &file_facts::FileFacts, files: &mut Vec<Value>| {
            let mut entry = json!({
                "file": under_base,
                "abs_path": full.to_string_lossy(),
                "lines": f.loc,
            });
            if f.complexity_known {
                entry["cyclomatic_complexity"] = f.cyclomatic_complexity_total.into();
                entry["functions"] = f.function_count.into();
                entry["complexity_rank"] = f.rank.clone().into();
            }
            entry["git"] = json!(Facts::of(f, None).git);
            files.push(entry);
        };

    match tracked {
        Some(rels) => {
            // Both sides repo-relative, so a symlinked path (macOS `/tmp`)
            // still matches its tracked files.
            let base_relative = cache::relative_to_root(&base, &repo_root);
            for rels in rels.chunks(file_facts::RESOLVE_CHUNK) {
                let fulls: Vec<std::path::PathBuf> =
                    rels.iter().map(|rel| repo_root.join(rel)).collect();
                let facts_map = file_facts::get_batch(&fulls, &repo_root);
                for rel in rels {
                    let full = repo_root.join(rel);
                    let under = match Path::new(rel).strip_prefix(&base_relative) {
                        Ok(p) => p.to_string_lossy().to_string(),
                        Err(_) => continue,
                    };
                    total_count += 1;
                    if let Some(f) = facts_map.get(rel) {
                        push_facts(under, &full, f, &mut files);
                    }
                }
            }
        }
        None => {
            let mut walked = crate::repo_files::walk_files(&base);
            walked.sort();
            for walked in walked.chunks(file_facts::RESOLVE_CHUNK) {
                let normalized: Vec<std::path::PathBuf> = walked
                    .iter()
                    .map(|path| repo_root.join(cache::relative_to_root(path, &repo_root)))
                    .collect();
                let facts_map = file_facts::get_batch(&normalized, &repo_root);
                for full in walked {
                    total_count += 1;
                    let under = full
                        .strip_prefix(&base)
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_else(|_| full.to_string_lossy().to_string());
                    let rel = cache::relative_to_root(full, &repo_root);
                    if let Some(f) = facts_map.get(&rel) {
                        push_facts(under, full, f, &mut files);
                    }
                }
            }
        }
    }

    let ccn_total: i64 = files
        .iter()
        .map(|f| f["cyclomatic_complexity"].as_i64().unwrap_or(0))
        .sum();
    let loc_total: i64 = files.iter().map(|f| f["lines"].as_i64().unwrap_or(0)).sum();

    json!({
        "directory": path.to_string_lossy(),
        "file_count": total_count,
        "cyclomatic_complexity_total": ccn_total,
        "loc_total": loc_total,
        "files": files,
        "nearest_doc": crate::digest::nearest_doc(path, &repo_root),
    })
}

/// One path's document, or — for several — each path's document in order,
/// each printed under its own `== path ==` heading the way `context` prints
/// several paths, sharing the budget evenly.
pub fn run(paths: &[PathBuf], as_json: bool, brief: bool) -> Result<Value> {
    if let [path] = paths {
        crate::pathval::require_exists(path, "PATH")?;
        return one(path, as_json, brief, crate::output::budget());
    }
    let share = crate::output::budget().map(|budget| budget / paths.len().max(1));
    let mut documents = Vec::with_capacity(paths.len());
    for path in paths {
        if !path.exists() {
            crate::pathval::report(path, "PATH", "does not exist");
            continue;
        }
        if !as_json {
            println!("== {} ==", path.display());
        }
        documents.push(one(path, as_json, brief, share)?);
    }
    Ok(crate::output::document(
        json!({"paths": paths}),
        json!({}),
        json!(documents),
        json!({"paths": documents.len()}),
    ))
}

fn one(path: &Path, as_json: bool, brief: bool, budget: Option<usize>) -> Result<Value> {
    let p = cache::absolutize(path);
    let ((mut info, shown_facts), _) = rayon::join(
        || if p.is_file() { file_info(&p) } else { (dir_info(&p), None) },
        || repo_context::metrics(&cache::worktree_root_for(&p).unwrap_or_else(|| cache::display_root(&p))),
    );
    let summary = super::repo_counts(&p).summary;
    info["repo_context"] = repo_context::repo_context(&summary);

    let mut shown = Delivery::default();
    if let Some(directory) = p
        .parent()
        .filter(|_| p.is_file())
        .and_then(|directory| super::context::directory_facts(directory, &mut shown, !as_json))
    {
        info["facts"]["directory"] = Value::Object(directory);
    }
    if !as_json {
        let mut answer = match p.is_file() {
            true => file_human(&info, shown_facts.as_ref(), &p, !brief, budget, &mut shown),
            false => dir_human(&info, &mut shown),
        };
        if let Some(footer) = crate::repo_context::footer(&p, &summary, Some(&mut shown)) {
            answer.push_str(&format!("\n{footer}\n"));
        }
        let room = budget.map(|budget| budget.saturating_sub(crate::output::width(&answer)));
        print!("{answer}{}", crate::docs::reached(std::slice::from_ref(&p), room, "trace_info", &mut shown));
        std::io::stdout().flush()?;
        shown.commit();
    }
    Ok(enveloped(info, p.is_file()))
}

/// Re-slot the internal flat value into the one document shape. The human
/// renderers read the flat value, so this runs after them rather than
/// forcing every renderer to walk one level deeper.
fn enveloped(info: Value, is_file: bool) -> Value {
    if is_file {
        // The front matter's keys, then what else `info` found, under the
        // repo-relative path every other command keys a file by.
        let mut entry = info["facts"].as_object().cloned().unwrap_or_default();
        let file = entry["file"].as_str().unwrap_or_default().to_string();
        for key in ["surface", "leading_comment", "top_callers", "dependencies"] {
            entry.insert(key.into(), info[key].clone());
        }
        return crate::output::document(
            json!({"file": info["file"]}),
            json!({
                "files": {file: entry},
                "repo": info["repo_context"],
            }),
            json!(info["functions"]),
            info.get("function_count").map_or_else(|| json!({}), |count| json!({"functions": count})),
        );
    }
    crate::output::document(
        json!({"directory": info["directory"]}),
        json!({
            "nearest_doc": info["nearest_doc"],
            "repo": info["repo_context"],
        }),
        info["files"].clone(),
        json!({
            "files": info["file_count"],
            "lines": info["loc_total"],
            "cyclomatic_complexity": info["cyclomatic_complexity_total"],
        }),
    )
}

/// A file's info as text, its front matter offered through `record`, which
/// the caller saves once the text is flushed.
fn file_human(
    info: &Value,
    shown_facts: Option<&Facts>,
    path: &Path,
    full: bool,
    budget: Option<usize>,
    record: &mut Delivery,
) -> String {
    let front_matter = info["facts"]
        .as_object()
        .map(|map| summary::front_matter_once(None, path, shown_facts, map, record, true))
        .unwrap_or_default();
    let surface: Vec<surface::Row> =
        serde_json::from_value(info["surface"].clone()).unwrap_or_default();
    // The rows take at most half the budget; the digest and function table
    // below take the rest.
    let file = info["file"].as_str().unwrap_or("");
    let rows = surface::delivered(&surface, file, None, budget.map(|b| b / 2), path, record, None);
    // The table repeats functions the rows already name, so it is detail:
    // it keeps the most complex that fit what is left.
    let mut table_room = budget.map(|b| b.saturating_sub(front_matter.len() + rows.len() + 1_000));
    let mut out = front_matter + &rows;
    if let Some(lc) = info["leading_comment"].as_str() {
        out.push_str("\nPurpose (from leading comment):\n");
        for line in lc.lines() {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if let Some(callers) = info["top_callers"].as_array() {
        if !callers.is_empty() {
            out.push_str("\nTop callers (modules depending on this file):\n");
            for c in callers {
                let label = c["label"].as_str().unwrap_or("");
                let kind = c["kind"].as_str().unwrap_or("");
                let where_ = match (c["source_line"].as_i64(), c["source_file"].as_str()) {
                    (Some(l), Some(f)) => format!(" — {f}:{l}"),
                    (None, Some(f)) => format!(" — {f}"),
                    _ => String::new(),
                };
                let purpose = c["purpose"]
                    .as_str()
                    .map(|s| format!("  {s}"))
                    .unwrap_or_default();
                out.push_str(&format!("  {label} ({kind}){where_}{purpose}\n"));
            }
        }
    }
    if let Some(deps) = info["dependencies"].as_array() {
        if !deps.is_empty() {
            out.push_str("\nImmediate dependencies (modules this file imports):\n");
            for d in deps {
                out.push_str(&format!(
                    "  {}  [{}]\n",
                    d["module"].as_str().unwrap_or(""),
                    d["confidence"].as_str().unwrap_or("")
                ));
            }
        }
    }
    out.push('\n');
    if info.get("function_count").is_none() {
        return out;
    }
    let mut funcs: Vec<&Value> = info["functions"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    funcs.sort_by(|a, b| {
        b["cyclomatic_complexity"]
            .as_i64()
            .cmp(&a["cyclomatic_complexity"].as_i64())
    });
    let total = funcs.len();
    let shown: Vec<&Value> = if full {
        funcs.clone()
    } else {
        funcs.iter().take(3).cloned().collect()
    };
    out.push_str(&format!(
        "Functions ({} of {}):\n",
        if full { "all" } else { "top 3 by complexity" },
        total
    ));
    let mut printed = 0;
    for f in &shown {
        let row = format!(
            "  {:>3}  {:>4} loc  {}  L{}-{}",
            f["cyclomatic_complexity"].as_i64().unwrap_or(0),
            f["nloc"].as_i64().unwrap_or(0),
            f["name"].as_str().unwrap_or(""),
            f["start_line"].as_i64().unwrap_or(0),
            f["end_line"].as_i64().unwrap_or(0),
        );
        if let Some(room) = table_room.as_mut() {
            if row.len() + 1 > *room {
                break;
            }
            *room -= row.len() + 1;
        }
        out.push_str(&format!("{row}\n"));
        printed += 1;
    }
    if printed < shown.len() {
        out.push_str(&format!("{}\n", crate::output::trimmed_line(shown.len() - printed, shown.len(), "functions")));
    }
    if !full && total > 3 {
        out.push_str(&format!("  … {} more (run without --brief to see all)\n", total - 3));
    }
    out
}

/// A directory's front matter, then its most complex files, each with its
/// facts once per agent context through `delivery`, and its digest, as text.
fn dir_human(info: &Value, delivery: &mut Delivery) -> String {
    let mut front_matter = serde_json::Map::new();
    front_matter.insert("directory".into(), info["directory"].clone());
    front_matter.insert("files".into(), info["file_count"].clone());
    front_matter.insert("lines".into(), info["loc_total"].clone());
    front_matter.insert("cyclomatic_complexity".into(), info["cyclomatic_complexity_total"].clone());
    if !info["nearest_doc"].is_null() {
        front_matter.insert("nearest_doc".into(), info["nearest_doc"].clone());
    }
    let mut out = summary::front_matter(&front_matter);
    out.push_str("Files (top 20 by complexity, with file digest):\n");
    let mut files: Vec<&Value> = info["files"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    files.sort_by(|a, b| {
        b["cyclomatic_complexity"]
            .as_i64()
            .cmp(&a["cyclomatic_complexity"].as_i64())
    });
    let selected: Vec<&Value> = files.into_iter().take(20).collect();
    let directory = Path::new(info["directory"].as_str().unwrap_or(""));
    let repo_root =
        cache::worktree_root_for(directory).unwrap_or_else(|| cache::display_root(directory));
    let paths: Vec<std::path::PathBuf> = selected
        .iter()
        .filter_map(|file| file["abs_path"].as_str())
        .map(Path::new)
        .map(|path| repo_root.join(cache::relative_to_root(path, &repo_root)))
        .collect();
    let facts = file_facts::get_batch(&paths, &repo_root);
    for f in selected {
        let mut headline = Value::Object(
            ["cyclomatic_complexity", "lines", "functions", "complexity_rank"]
                .into_iter()
                .filter_map(|key| f.get(key).map(|value| (key.to_string(), value.clone())))
                .collect(),
        );
        let mut lines = headline.as_object().cloned().unwrap_or_default();
        lines.insert("git.status".into(), f["git"]["status"].clone());
        if f["git"]["status"] != "unmodified" {
            headline["git"] = f["git"]["status"].clone();
        }
        let file = f["file"].as_str().unwrap_or("");
        let path = f["abs_path"].as_str().map_or_else(|| repo_root.join(file), std::path::PathBuf::from);
        match crate::summary::offer_lines(delivery, &path, lines) {
            Some(_) => out.push_str(&format!("  {file}  {}\n", crate::yamlfmt::flow(&headline, false))),
            None => out.push_str(&format!("  {file}\n")),
        }
        // Per-file digest block: Purpose + Top fns (the 3 hottest
        // functions with their start lines, from the AST backend).
        if let Some(abs) = f["abs_path"].as_str() {
            let relative = cache::relative_to_root(Path::new(abs), &repo_root);
            let purpose = facts.get(&relative).and_then(|facts| facts.leading_comment.as_deref());
            if let Some(first) = purpose.and_then(|purpose| purpose.lines().next()) {
                out.push_str(&format!("        Purpose: {first}\n"));
            }
            if let Some(mut fns) = facts.get(&relative).map(|facts| facts.functions.clone()) {
                fns.sort_by_key(|function| std::cmp::Reverse(function.cyclomatic_complexity));
                let top: Vec<String> = fns
                    .iter()
                    .take(3)
                    .map(|fn_| format!("{}() L{}", fn_.name, fn_.start_line))
                    .collect();
                if !top.is_empty() {
                    out.push_str(&format!("        Top fns: {}\n", top.join("  ")));
                }
            }
        }
    }
    out
}
