pub mod api;
pub mod blame;
pub mod cache;
pub mod callers;
pub mod context;
pub mod defines;
pub mod diff;
pub mod docs;
pub mod docs_prime;
pub mod doctor;
pub mod find;
pub mod glob_match;
pub mod grep;
pub mod history;
pub mod info;
pub mod list_;
pub mod logs;
pub mod pattern;
pub mod reach;
pub mod read;
pub mod stats;
pub mod status;
pub mod structure;
pub mod tree;

use crate::{relations, repo_context};
use std::path::Path;

pub fn repo_counts(path: &Path) -> repo_context::Counts {
    let root = crate::cache::worktree_root_for(path).unwrap_or_else(|| crate::cache::display_root(path));
    let index = relations::ready(&root);
    repo_context::counted(repo_context::metrics(&root).per_file.clone(), index.as_deref().map(|index| |file: &str| index.complexity(file)))
}
