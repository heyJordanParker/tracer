//! What a PHP call on a class can reach: the class's lineage, the return
//! types its methods state, and the test case `$this` names in a Pest test.

use crate::extraction::{self, RefShape};
use crate::file_facts::{self, FileFacts};
use crate::relations::modules::ModulePaths;
use crate::relations::{resolves_as, same_name, shape_matches, Candidate, Relations};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct ReturnTypes(HashMap<(String, String), Option<String>>);

impl ReturnTypes {
    pub(super) fn stated(
        &self,
        reference: &extraction::Reference,
        bound_outside: impl Fn(&extraction::Reference) -> bool,
        candidates: &[&Candidate],
        ancestry: &Ancestry,
    ) -> Option<extraction::Reference> {
        let receiver = reference.receiver.as_deref().filter(|receiver| receiver.contains("->"))?;
        let first = extraction::Reference {
            receiver: receiver.split("->").next().map(str::to_string),
            ..reference.clone()
        };
        let class = if bound_outside(&first) {
            None
        } else {
            self.class_of(receiver).ok().flatten()
        }
        .filter(|class| {
            class_declares(candidates, class)
                || ancestry
                    .ancestors(class, &ancestry.relations.defined_in(class).collect::<Vec<&str>>())
                    .iter()
                    .any(|(ancestor, _)| class_declares(candidates, ancestor))
        });
        Some(extraction::Reference {
            receiver: class,
            ..reference.clone()
        })
    }

    fn class_of(&self, receiver: &str) -> Result<Option<String>, (String, String)> {
        let mut steps = receiver.split("->");
        let mut class = steps.next().unwrap_or_default().to_string();
        for step in steps {
            let method = step.trim_end_matches("()");
            match self.0.get(&(class.to_ascii_lowercase(), method.to_ascii_lowercase())) {
                Some(Some(returned)) => class = returned.clone(),
                Some(None) => return Ok(None),
                None => return Err((class, method.to_string())),
            }
        }
        Ok(Some(class))
    }

    pub(super) fn read(&mut self, receivers: &[&str], relations: &Relations, modules: &ModulePaths, repo_root: &Path) {
        loop {
            let unread: BTreeSet<(String, String)> =
                receivers.iter().filter_map(|receiver| self.class_of(receiver).err()).collect();
            if unread.is_empty() {
                return;
            }
            let declaring: Vec<PathBuf> = unread
                .iter()
                .flat_map(|(_, method)| relations.defined_in(method))
                .collect::<BTreeSet<&str>>()
                .into_iter()
                .map(|path| repo_root.join(path))
                .collect();
            let facts = file_facts::extracted(&declaring, repo_root);
            for (class, method) in unread {
                let returned = declared_return(&class, &method, &facts, relations, modules);
                self.0.insert((class.to_ascii_lowercase(), method.to_ascii_lowercase()), returned);
            }
        }
    }
}

fn declared_return(
    class: &str,
    method: &str,
    facts: &HashMap<String, FileFacts>,
    relations: &Relations,
    modules: &ModulePaths,
) -> Option<String> {
    let php = Some("php");
    let mut returned = facts
        .iter()
        .filter(|(_, f)| resolves_as(f.language.as_deref()) == php)
        .filter_map(|(path, f)| f.extraction.as_ref().map(|extracted| (path, extracted)))
        .flat_map(|(path, extracted)| {
            extracted
                .declarations
                .iter()
                .filter(|declaration| {
                    declaration.kind == "function"
                        && same_name(php, &declaration.name, method)
                        && declaration.container.as_deref().is_some_and(|container| same_name(php, container, class))
                })
                .map(move |declaration| {
                    let written = declaration.returned_class.as_deref()?;
                    let (named, qualified) = match written.rsplit_once('\\') {
                        Some((module, named)) => (named, Some(stated_import(module, named, declaration.line))),
                        None => (written, None),
                    };
                    let outside = qualified.iter().chain(&extracted.imports).any(|import| {
                        relations
                            .resolve_import(path, import, php, modules, &extracted.imports)
                            .invalid_bindings
                            .iter()
                            .any(|binding| same_name(php, binding, named))
                    });
                    (!outside).then(|| named.to_string())
                })
        });
    let first = returned.next()??;
    returned
        .all(|other| other.is_some_and(|other| same_name(php, &other, &first)))
        .then_some(first)
}

/// The `use module\named;` a return type stated by its full name stands for,
/// so the type reaches outside the repository exactly when that `use` would.
fn stated_import(module: &str, named: &str, line: i64) -> extraction::Import {
    extraction::Import {
        module: module.to_string(),
        symbol: Some(named.to_string()),
        locals: Vec::new(),
        line,
        end_line: line,
        block: None,
        visibility: None,
    }
}

/// The PHP types the index's files declare, each with what it inherits from,
/// read from each file's [`Built`], so walking a lineage reads no file.
pub(super) struct Ancestry<'r> {
    relations: &'r Relations,
    modules: &'r ModulePaths<'r>,
    declared: HashMap<String, Vec<DeclaredType<'r>>>,
}

type DeclaredType<'r> = (&'r str, &'r str, &'r str, &'r [(String, bool)]);

impl<'r> Ancestry<'r> {
    pub(super) fn new(relations: &'r Relations, modules: &'r ModulePaths<'r>) -> Self {
        let mut declared: HashMap<String, Vec<DeclaredType<'r>>> = HashMap::new();
        for (file, built) in &relations.built_from {
            for (full_name, kind, supertypes) in &built.inherits {
                declared
                    .entry(last_segment(full_name).to_ascii_lowercase())
                    .or_default()
                    .push((&**file, full_name.as_str(), kind.as_str(), supertypes.as_slice()));
            }
        }
        Ancestry { relations, modules, declared }
    }

    pub(super) fn declaring_member<'c>(&self, target: &str, candidates: &[&'c Candidate]) -> Vec<&'c Candidate> {
        let named = |full_name: &str| -> Vec<&'c Candidate> {
            let declared: Vec<(&'c Candidate, String)> = candidates
                .iter()
                .filter(|candidate| candidate.language.as_deref() == Some("php"))
                .map(|candidate| (*candidate, candidate.declaration.full_name()))
                .filter(|(_, declared)| declared.eq_ignore_ascii_case(full_name))
                .collect();
            let exact: Vec<&'c Candidate> =
                declared.iter().filter(|(_, declared)| declared == full_name).map(|(candidate, _)| *candidate).collect();
            if exact.is_empty() { declared.into_iter().map(|(candidate, _)| candidate).collect() } else { exact }
        };
        let declared = named(target);
        let Some((class, member)) = target.rsplit_once('\\').filter(|_| declared.is_empty()) else {
            return declared;
        };
        let mut seen = HashSet::from([class.to_ascii_lowercase()]);
        let search = |start: Vec<&'r str>, seen: &mut HashSet<String>| -> Vec<&'c Candidate> {
            let mut stack: Vec<&'r str> = start.into_iter().rev().collect();
            while let Some(at) = stack.pop() {
                if !seen.insert(at.to_ascii_lowercase()) {
                    continue;
                }
                let inherited = named(&format!("{at}\\{member}"));
                if !inherited.is_empty() {
                    return inherited;
                }
                stack.extend(self.supertypes_named(at).into_iter().rev().map(|(supertype, _)| supertype));
            }
            Vec::new()
        };
        let mut interfaces: Vec<&'r str> = Vec::new();
        let mut class: Option<&str> = Some(class);
        while let Some(at) = class.take() {
            let supertypes = self.supertypes_named(at);
            let of_kind =
                |wanted: &str| supertypes.iter().filter(|(_, kind)| *kind == wanted).map(|(supertype, _)| *supertype).collect();
            let from_traits = search(of_kind("trait"), &mut seen);
            if !from_traits.is_empty() {
                return from_traits;
            }
            interfaces.extend(of_kind("interface"));
            class = supertypes
                .iter()
                .find(|(_, kind)| !matches!(*kind, "trait" | "interface"))
                .map(|(parent, _)| *parent)
                .filter(|parent| seen.insert(parent.to_ascii_lowercase()));
            let from_parent = class.map(|parent| named(&format!("{parent}\\{member}"))).unwrap_or_default();
            if !from_parent.is_empty() {
                return from_parent;
            }
        }
        search(interfaces, &mut seen)
    }

    fn supertypes_named(&self, full_name: &str) -> Vec<(&'r str, &'r str)> {
        self.types_named(full_name)
            .flat_map(|(_, _, _, supertypes)| supertypes.iter())
            .filter_map(|(supertype, _)| {
                let kind = self.types_named(supertype).map(|(_, _, kind, _)| *kind).next()?;
                Some((supertype.as_str(), kind))
            })
            .collect()
    }

    fn types_named<'s>(&'s self, full_name: &'s str) -> impl Iterator<Item = &'s DeclaredType<'r>> {
        self.declared
            .get(&last_segment(full_name).to_ascii_lowercase())
            .into_iter()
            .flatten()
            .filter(move |(_, declared, _, _)| declared.eq_ignore_ascii_case(full_name))
    }

    /// The files that declare the type `file` names `supertype`: the ones it
    /// imports when a `use` of it binds the name, else the ones in its own
    /// directory, its namespace under PSR-4, else every one. A `use` that
    /// reaches no file of the repository names a type outside it.
    fn declaring(&self, file: &str, supertype: &str, bound: bool) -> Vec<&'r str> {
        let declaring: Vec<&'r str> = self.relations.defined_in(supertype).collect();
        if bound {
            return declaring
                .into_iter()
                .filter(|declared| self.relations.importers_of(declared).iter().any(|importer| &*importer.file == file))
                .collect();
        }
        let directory = Path::new(file).parent();
        let beside: Vec<&'r str> = declaring
            .iter()
            .copied()
            .filter(|declared| Path::new(declared).parent() == directory)
            .collect();
        if beside.is_empty() { declaring } else { beside }
    }

    /// Each supertype the declarations of `class` in the files `keep` admits
    /// write, with the file that writes it, last first.
    fn supertypes_of(&self, class: &str, keep: impl Fn(&str) -> bool) -> Vec<(&'r str, &'r str, bool)> {
        let mut written: Vec<(&'r str, &'r str, bool)> = self
            .declared
            .get(&class.to_ascii_lowercase())
            .into_iter()
            .flatten()
            .filter(|(declared, _, _, _)| keep(declared))
            .flat_map(|&(declared, _, _, supertypes)| {
                supertypes.iter().map(move |(supertype, bound)| (declared, last_segment(supertype), *bound))
            })
            .collect();
        written.reverse();
        written
    }

    /// The files that declare the class a reference at `line` of `file`
    /// names `class`. An unqualified name is read through the `use` items of
    /// the file. A qualified name is its full name, written after a leading
    /// `\` or after the path of the `use` that binds its first segment, read
    /// the way a `use` of that full name resolves, else every declaration of
    /// its last segment.
    pub(super) fn named_in(&self, file: &str, class: &str, line: i64, imports: &[extraction::Import]) -> Vec<&'r str> {
        let binds =
            |import: &extraction::Import, name: &str| import.binding().is_some_and(|binding| binding.eq_ignore_ascii_case(name));
        let Some((first, rest)) = class.split_once('\\') else {
            return self.declaring(file, class, imports.iter().any(|import| binds(import, class)));
        };
        let full = match first {
            "" => Some(rest.to_string()),
            _ => imports.iter().find(|import| binds(import, first)).map(|import| match &import.symbol {
                Some(symbol) => format!("{}\\{symbol}\\{rest}", import.module),
                None => format!("{}\\{rest}", import.module),
            }),
        };
        let reached = match full.as_deref().and_then(|full| full.rsplit_once('\\')) {
            Some((module, named)) => {
                let import = stated_import(module, named, line);
                self.relations.resolve_import(file, &import, Some("php"), self.modules, imports).targets
            }
            None => Vec::new(),
        };
        let declaring: Vec<&'r str> = self.relations.defined_in(class.rsplit('\\').next().unwrap_or(class)).collect();
        let named: Vec<&'r str> =
            declaring.iter().copied().filter(|declared| reached.iter().any(|(target, _, _)| target == declared)).collect();
        if named.is_empty() { declaring } else { named }
    }

    pub(super) fn without_namesakes<'c>(
        &self,
        file: &str,
        class: &str,
        line: i64,
        imports: &[extraction::Import],
        candidates: &[&'c Candidate],
    ) -> Vec<&'c Candidate> {
        let named = self.named_in(file, class, line, imports);
        candidates
            .iter()
            .copied()
            .filter(|candidate| {
                named.contains(&candidate.file.as_str())
                    || !shape_matches(candidate, Some("php"), RefShape::Static, Some(class))
            })
            .collect()
    }

    /// Every type the declarations of `class` in `files` inherit from,
    /// nearest first, each with the files that declare it, the way PHP looks
    /// a method up: its traits, then its parent and all the parent inherits,
    /// then its interfaces.
    fn ancestors(&self, class: &str, files: &[&str]) -> Vec<(String, Vec<&'r str>)> {
        let mut seen = HashSet::from([class.to_ascii_lowercase()]);
        let mut lineage = Vec::new();
        let mut stack = self.supertypes_of(class, |declared| files.contains(&declared));
        while let Some((written_in, supertype, bound)) = stack.pop() {
            let declaring = self.declaring(written_in, supertype, bound);
            if declaring.is_empty() || !seen.insert(supertype.to_ascii_lowercase()) {
                continue;
            }
            stack.extend(self.supertypes_of(supertype, |declared| declaring.contains(&declared)));
            lineage.push((supertype.to_string(), declaring));
        }
        lineage
    }

    /// A PHP member or static call in `file` on a class that declares no
    /// method of its name, read as a call on the nearest ancestor that does,
    /// with the methods of that ancestor it reaches.
    pub(super) fn inherited<'c>(
        &self,
        file: &str,
        imports: &[extraction::Import],
        reference: &extraction::Reference,
        candidates: &[&'c Candidate],
    ) -> Option<(extraction::Reference, Vec<&'c Candidate>)> {
        let php = Some("php");
        let class = reference.receiver.as_deref()?;
        if reference.shape == RefShape::Free
            || candidates
                .iter()
                .any(|candidate| shape_matches(candidate, php, reference.shape, Some(class)))
        {
            return None;
        }
        let named = self.named_in(file, class, reference.line, imports);
        self.ancestors(class.rsplit('\\').next().unwrap_or(class), &named)
            .into_iter()
            .find_map(|(ancestor, declaring)| {
                let reached: Vec<&'c Candidate> = candidates
                    .iter()
                    .copied()
                    .filter(|candidate| {
                        declaring.contains(&candidate.file.as_str())
                            && shape_matches(candidate, php, reference.shape, Some(&ancestor))
                    })
                    .collect();
                (!reached.is_empty()).then(|| {
                    let inherited = extraction::Reference {
                        receiver: Some(ancestor),
                        ..reference.clone()
                    };
                    (inherited, reached)
                })
            })
    }

    /// Each candidate's lineage: the types its PHP class inherits from.
    pub(super) fn lineages(&self, candidates: &[&Candidate]) -> Vec<Vec<(String, Vec<&'r str>)>> {
        candidates
            .iter()
            .map(|candidate| match (candidate.language.as_deref(), &candidate.declaration.container) {
                (Some("php"), Some(container)) => self.ancestors(container, &[candidate.file.as_str()]),
                _ => Vec::new(),
            })
            .collect()
    }
}

/// The candidates a call on `class`, declared in `declaring`, may also reach
/// at run time: each method of a type whose lineage holds that class.
pub(super) fn overrides<'c>(
    class: &str,
    declaring: &[&str],
    candidates: &[&'c Candidate],
    lineages: &[Vec<(String, Vec<&str>)>],
) -> Vec<&'c Candidate> {
    candidates
        .iter()
        .zip(lineages)
        .filter(|(_, lineage)| {
            lineage.iter().any(|(ancestor, files)| {
                same_name(Some("php"), ancestor, class) && files.iter().any(|file| declaring.contains(file))
            })
        })
        .map(|(candidate, _)| *candidate)
        .collect()
}

fn last_segment(full_name: &str) -> &str {
    full_name.rsplit('\\').next().unwrap_or(full_name)
}

/// Whether `class` declares a method among `candidates`.
fn class_declares(candidates: &[&Candidate], class: &str) -> bool {
    let php = Some("php");
    candidates.iter().any(|candidate| {
        candidate.language.as_deref() == php
            && candidate
                .declaration
                .container
                .as_deref()
                .is_some_and(|container| same_name(php, container, class))
    })
}

/// A PHP reference whose receiver is `$this` outside every class, as in a
/// Pest test's closure, with `$this` read as the test case class its
/// directory binds, or as no class.
pub(super) fn bound_this(reference: &extraction::Reference, test_case: Option<&str>) -> Option<extraction::Reference> {
    let rest = reference.receiver.as_deref()?.strip_prefix("$this")?;
    Some(extraction::Reference {
        receiver: test_case.map(|class| format!("{class}{rest}")),
        ..reference.clone()
    })
}
