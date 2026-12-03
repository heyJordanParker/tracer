//! Architecture-graph commands: callers, defines, structure, dependencies,
//! usages (both symbol and `--path` modes). These read the relations index
//! in the `file/` cache namespace.
//!
//! The contract these tests pin is not "the expected node appears" — a graph
//! that links everything to everything would pass that. They pin:
//!   * absence — a known-unrelated symbol is asserted NOT a caller / dependency
//!     / dependent (false-positive detection),
//!   * exact transitive reach at explicit depths over a hand-built A→B→C→D
//!     chain (a traversal that ignores depth or collapses to direct-only
//!     fails),
//!   * edge confidence (EXTRACTED vs INFERRED) on a fixture that produces
//!     more than one class,
//!   * exact path-mode centrality / coupling ordering on a fixture whose
//!     ranking is hand-determinable.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::os::unix::fs::symlink;
use tracer_cli_tests::{standard_repo, Fixture};

// ---------------------------------------------------------------------------
// Fixtures with hand-determined expected graphs
// ---------------------------------------------------------------------------

/// A strict four-module Python import chain `a → b → c → d`, each module
/// importing exactly the next module's single function and calling it.
///
/// Hand-determined graph (verified against the built binary):
///   * forward (dependencies) resolves to *symbol* nodes:
///     `pkg/a.py::a_fn` → `pkg/b.py::b_fn` → `pkg/c.py::c_fn` → `pkg/d.py::d_fn`
///   * reverse (dependents) resolves to *module* nodes:
///     `pkg/d.py::d_fn` ← `module::pkg.c` ← `module::pkg.b` ← `module::pkg.a`
///
/// The directional kind asymmetry (symbol forward, module reverse) is
/// inherent to the graph model — edge sources are modules, edge targets are
/// resolved symbols — and is asserted exactly, not normalized away.
fn chain_repo() -> Fixture {
    let f = Fixture::new();
    f.write("pkg/__init__.py", "");
    f.write(
        "pkg/a.py",
        "from pkg.b import b_fn\n\ndef a_fn(x):\n    return b_fn(x)\n",
    );
    f.write(
        "pkg/b.py",
        "from pkg.c import c_fn\n\ndef b_fn(x):\n    return c_fn(x)\n",
    );
    f.write(
        "pkg/c.py",
        "from pkg.d import d_fn\n\ndef c_fn(x):\n    return d_fn(x)\n",
    );
    f.write("pkg/d.py", "def d_fn(x):\n    return x + 1\n");
    // `lone.py` is an island: defined, never imported, imports nothing
    // internal. It must never appear in any chain query — the absence anchor.
    f.write("lone.py", "def lone_fn():\n    return 0\n");
    f.commit("chain repo");
    f
}

/// The one result row for `node_id`. The graph commands return a row list,
/// so a test that means "the entry for this symbol" says so.
fn symbol<'a>(v: &'a serde_json::Value, node_id: &str) -> &'a serde_json::Value {
    v["results"]
        .as_array()
        .unwrap_or_else(|| panic!("results must be a row list: {v}"))
        .iter()
        .find(|row| row["node_id"].as_str() == Some(node_id))
        .unwrap_or_else(|| panic!("no result row for {node_id}: {v}"))
}

/// The facts the document carries for `path`, out of the `context` slot
/// where every command keeps its enrichment.
fn facts_of<'a>(v: &'a serde_json::Value, path: &str) -> &'a serde_json::Value {
    let facts = &v["files"][path];
    assert!(facts.is_object(), "no facts for {path}: {v}");
    facts
}

/// The chain fixture's files are each one settled commit that no deploy
/// branch carries.
fn assert_settled_local_file(facts: &serde_json::Value) {
    assert_eq!(facts["git"]["commits"], 1, "{facts}");
    assert_eq!(facts["git"]["commits_last_30_days"], 1, "{facts}");
    assert_eq!(facts["git"]["status"], "unmodified", "{facts}");
    assert!(facts["git"]["on_deploy_branches"].is_null(), "{facts}");
}

/// Helper: collect `node_id`s from a dependency/dependent array.
fn node_ids(arr: &serde_json::Value) -> Vec<String> {
    arr.as_array()
        .unwrap()
        .iter()
        .map(|d| d["node_id"].as_str().unwrap().to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// callers
// ---------------------------------------------------------------------------

#[test]
fn callers_resolves_cross_file_importer() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["callers", "helper", "--json"]);
    r.ok();
    let v = r.view();
    // helper is defined in src/util.py and imported by src/app.py.
    let entry = &symbol(&v, "src/util.py::helper");
    assert_eq!(entry["symbol"], "helper");
    let callers = entry["callers"].as_array().unwrap();
    assert!(
        callers
            .iter()
            .any(|c| c["source_file"].as_str() == Some("src/app.py")),
        "app.py should be a caller of helper: {:?}",
        callers
    );
}

#[test]
fn callers_excludes_unrelated_symbol() {
    // Absence guard: `lone_fn` is referenced by nobody, so no use site
    // may be reported. A graph that links everything would report a
    // bogus caller here.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["callers", "lone_fn", "--json"]);
    r.ok();
    let v = r.view();
    let callers = symbol(&v, "lone.py::lone_fn")["callers"]
        .as_array()
        .unwrap();
    assert!(
        callers.is_empty(),
        "lone_fn has no referencer; callers must be empty, got {:?}",
        callers
    );

    // `d_fn`'s only use site is the call inside `c_fn` at pkg/c.py:4. With
    // function-granular reference edges the source node is the CALLING
    // FUNCTION `pkg/c.py::c_fn` — not the module `module::pkg.c` and never
    // pkg.a / pkg.b. Asserting the *exact* caller set catches both an
    // over-connected graph and a regression back to module granularity.
    let r = f.trace(&["callers", "d_fn", "--json"]);
    r.ok();
    let v = r.view();
    let callers = symbol(&v, "pkg/d.py::d_fn")["callers"].as_array().unwrap();
    let ids = node_ids(&symbol(&v, "pkg/d.py::d_fn")["callers"]);
    assert_eq!(
        ids,
        vec!["pkg/c.py::c_fn".to_string()],
        "d_fn's only caller is the function c_fn (function-granular source): {:?}",
        callers
    );
    assert!(
        !ids.iter().any(|i| {
            i == "module::pkg.a"
                || i == "module::pkg.b"
                || i == "module::pkg.c"
                || i == "pkg/b.py::b_fn"
                || i == "pkg/a.py::a_fn"
        }),
        "transitive importers / the module itself must not appear as direct callers: {:?}",
        ids
    );
    // The use site is the call inside c_fn at pkg/c.py:4; the source node is
    // the function c_fn, and the count summary reports it as one resolved
    // caller with none ambiguous.
    let row = callers
        .iter()
        .find(|c| c["source_file"].as_str() == Some("pkg/c.py"))
        .unwrap_or_else(|| panic!("missing pkg/c.py use site: {:?}", callers));
    assert_eq!(row["source_line"].as_i64(), Some(4));
    assert_eq!(row["relation"].as_str(), Some("references"));
    assert_eq!(row["label"].as_str(), Some("c_fn"));
    assert_eq!(
        symbol(&v, "pkg/d.py::d_fn")["caller_count"].as_i64(),
        Some(1)
    );
    assert_eq!(
        symbol(&v, "pkg/d.py::d_fn")["resolved_count"].as_i64(),
        Some(1)
    );
    assert_eq!(
        symbol(&v, "pkg/d.py::d_fn")["ambiguous_count"].as_i64(),
        Some(0)
    );
}

#[test]
fn caller_row_carries_use_site_file_facts() {
    // Each caller row's use-site file carries its facts, so a `callers`
    // result tells the agent the file state of every place the symbol is
    // called without a second `read`/`info` call. `d_fn`'s sole use site is
    // the call inside `c_fn` at pkg/c.py:4 — a settled single-commit file no
    // deploy branch carries.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["callers", "d_fn", "--json"]);
    r.ok();
    let v = r.view();
    let row = symbol(&v, "pkg/d.py::d_fn")["callers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["source_file"].as_str() == Some("pkg/c.py"))
        .expect("missing pkg/c.py use site");
    let _ = row;
    assert_settled_local_file(facts_of(&v, "pkg/c.py"));
}

#[test]
fn usages_dependent_row_carries_file_facts() {
    // A downstream result row's file carries its facts. In the a→b→c→d
    // chain, d_fn's transitive dependents are the modules pkg.a/pkg.b/pkg.c.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["usages", "d_fn", "--json"]);
    r.ok();
    let v = r.view();
    let deps = symbol(&v, "pkg/d.py::d_fn")["dependents"]
        .as_array()
        .unwrap();
    let row = deps
        .iter()
        .find(|d| d["source_file"].as_str() == Some("pkg/c.py"))
        .expect("pkg/c.py must be a dependent of d_fn");
    let _ = row;
    assert_settled_local_file(facts_of(&v, "pkg/c.py"));
}

#[test]
fn defines_row_carries_definition_file_facts() {
    // Each `defines` row's file carries its facts, so a definition lookup
    // also tells the agent the file state of where the symbol lives. d_fn is
    // defined in pkg/d.py — a settled single-commit file.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["defines", "d_fn", "--json"]);
    r.ok();
    let v = r.view();
    let row = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["source_file"].as_str() == Some("pkg/d.py"))
        .expect("d_fn must be defined in pkg/d.py");
    let _ = row;
    assert_settled_local_file(facts_of(&v, "pkg/d.py"));
}

#[test]
fn structure_carries_file_facts() {
    // `trace structure <file>` carries the file's facts, so listing what a
    // file declares also surfaces that file's state. pkg/d.py is a settled
    // single-commit file.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["structure", "pkg/d.py", "--json"]);
    r.ok();
    let v = r.view();
    let file = v["paths"][0]
        .as_str()
        .expect("structure echoes the path it read");
    let facts = facts_of(&v, file);
    assert_eq!(facts["file"], "pkg/d.py", "{facts}");
    assert_eq!(facts["language"], "python", "{facts}");
    assert_settled_local_file(facts);
}

/// `callers` bounds its rows the way every other row command does: a
/// `--limit` with the `find` truncation contract, and nothing silently
/// dropped.
///
/// A member call fans out to one row per same-named candidate, so a common
/// method name multiplies: `get` in laravel-framework is declared 112 times
/// and its 2,055 call sites produce 224,908 rows. The cut must say how many
/// there were, say that it cut, and give the whole set back on request —
/// never decide for the caller that some of them do not exist.
#[test]
fn callers_truncates_by_limit_and_says_what_it_held_back() {
    let f = Fixture::new();
    for n in 0..11 {
        f.write(
            &format!("src/C{n}.php"),
            &format!("<?php\nclass C{n}\n{{\n    public function get()\n    {{\n        return {n};\n    }}\n}}\n"),
        );
    }
    // Three call sites × eleven candidates = 33 ambiguous rows.
    f.write(
        "src/call.php",
        "<?php\nfunction run($x)\n{\n    $x->get();\n    $x->get();\n    return $x->get();\n}\n",
    );
    f.commit("eleven methods named get");

    let whole = f.trace(&["callers", "get", "--limit", "1000", "--json"]);
    whole.ok();
    let v = whole.view();
    assert_eq!(
        v["total"].as_i64().unwrap(),
        33,
        "every candidate of every site is a row: {}",
        whole.stdout
    );
    assert_eq!(
        v["truncated"], false,
        "a limit above the total must not truncate: {}",
        whole.stdout
    );

    let cut = f.trace(&["callers", "get", "--limit", "5", "--json"]);
    cut.ok();
    let c = cut.view();
    assert_eq!(
        c["total"].as_i64().unwrap(),
        33,
        "the total must survive the cut: {}",
        cut.stdout
    );
    assert_eq!(
        c["truncated"], true,
        "a limit below the total must say it cut: {}",
        cut.stdout
    );
    assert_eq!(
        c["callers"].as_i64().unwrap(),
        5,
        "exactly `limit` rows survive: {}",
        cut.stdout
    );
    // The human render names the flag that returns the rest.
    let human = f.trace(&["callers", "get", "--limit", "5"]);
    human.ok();
    assert!(
        human.stdout.contains("see all: --limit 33"),
        "the cut must name the command that undoes it:\n{}",
        human.stdout
    );
}

#[test]
fn callers_unknown_symbol_exits_2() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["callers", "NoSuchSymbol_zzz"]);
    r.code_is(2);
    let said = r.combined();
    let root = f.root.canonicalize().unwrap();
    assert!(
        said.contains(&format!("Symbol 'NoSuchSymbol_zzz' not declared anywhere in {}.", root.display())),
        "a miss must name the symbol and the repository it searched: {said}"
    );
    assert!(said.contains("trace -C <repository>"), "a miss must name how to search another repository: {said}");
}

// ---------------------------------------------------------------------------
// defines
// ---------------------------------------------------------------------------

#[test]
fn defines_locates_symbol_definition() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["defines", "helper", "--json"]);
    r.ok();
    let v = r.view();
    assert_eq!(v["symbol"], "helper");
    // helper is defined in exactly one fixture file (src/util.py); the
    // absence assertion below proves no other file defines it, so the
    // count is exactly 1.
    assert_eq!(
        v["definitions"].as_i64().unwrap(),
        1,
        "helper is defined exactly once in the fixture: {}",
        v
    );
    let defs = v["results"].as_array().unwrap();
    assert!(
        defs.iter()
            .any(|d| d["source_file"].as_str() == Some("src/util.py")),
        "helper should be defined in src/util.py: {:?}",
        defs
    );
    // Absence: helper is not defined in any other fixture file.
    assert!(
        !defs.iter().any(|d| {
            let sf = d["source_file"].as_str().unwrap_or("");
            sf == "src/app.py" || sf == "lib/widget.php" || sf == "src/front.tsx"
        }),
        "helper must only be defined in src/util.py: {:?}",
        defs
    );
}

#[test]
fn defines_keeps_destructured_name_declaration() {
    let f = Fixture::new();
    f.write(
        "login.tsx",
        "const [flashError, setFlashError] = useState(readFlashError);\n",
    );
    f.commit("destructured TypeScript declaration");

    let result = f.trace(&["defines", "setFlashError", "--json"]);
    result.ok();
    let declaration = &result.view()["results"][0]["declaration"];
    assert_eq!(declaration["name"], "setFlashError", "{}", result.stdout);
    assert_eq!(
        declaration["header"],
        "const [flashError, setFlashError] = useState(readFlashError);",
        "{}",
        result.stdout
    );
}

#[test]
fn graph_rows_surface_declarations_and_keep_modules_unfabricated() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();

    let definitions = f.trace(&["defines", "helper", "--json"]);
    definitions.ok();
    let definitions_view = definitions.view();
    assert_eq!(
        definitions_view["results"][0]["declaration"]["name"], "helper",
        "{}",
        definitions.stdout
    );

    let dependencies = f.trace(&["dependencies", "main", "--json"]);
    dependencies.ok();
    let dependencies_view = dependencies.view();
    let dependency = dependencies_view["results"][0]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["node_id"] == "src/util.py::helper")
        .expect("main must depend on helper");
    assert_eq!(dependency["declaration"]["name"], "helper");

    let usages = f.trace(&["usages", "helper", "--json"]);
    usages.ok();
    let usages_view = usages.view();
    let dependent = usages_view["results"][0]["dependents"]
        .as_array()
        .unwrap()
        .first()
        .expect("helper must have an importing module");
    assert_eq!(dependent["kind"], "module");
    assert!(dependent["declaration"].is_null(), "{}", usages.stdout);

    let usage_path = f.trace(&["usages", "--path", "src/util.py", "--json"]);
    usage_path.ok();
    assert_eq!(
        usage_path.view()["results"][0]["declaration"]["name"],
        "helper"
    );

    let dependency_path = f.trace(&["dependencies", "--path", "src/app.py", "--json"]);
    dependency_path.ok();
    assert_eq!(dependency_path.view()["results"][0]["kind"], "module");
    assert!(dependency_path.view()["results"][0]["declaration"].is_null());
}

#[test]
fn defines_unknown_symbol_exits_2() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    f.trace(&["defines", "definitely_absent_qqq"]).code_is(2);
}

// ---------------------------------------------------------------------------
// structure — the graph resolution per declaration
// ---------------------------------------------------------------------------

#[test]
fn structure_resolves_each_declaration_to_its_graph_node() {
    // The row-level `node_id` is what makes a declaration addressable by
    // `callers` / `usages` / `dependencies`, and it is the resolution the
    // separate `symbols` command used to be the only way to see.
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["structure", "src/util.py", "--json"]);
    r.ok();
    let v = r.view();
    let ids: Vec<String> = v["symbols_by_kind"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|rows| rows.as_array().unwrap().iter())
        .filter_map(|s| s["node_id"].as_str().map(|x| x.to_string()))
        .collect();
    // src/util.py declares exactly one graph-resolved symbol, `helper`. The
    // exact set also proves no foreign file's symbols leak into the rows.
    assert_eq!(
        ids,
        vec!["src/util.py::helper".to_string()],
        "src/util.py must resolve exactly [src/util.py::helper]: {ids:?}"
    );
}

// ---------------------------------------------------------------------------
// upstream — transitive dependencies, exact depth
// ---------------------------------------------------------------------------

#[test]
fn dependencies_symbol_mode_returns_dependencies() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["dependencies", "main", "--json"]);
    r.ok();
    let v = r.view();
    let deps = symbol(&v, "src/app.py::main")["dependencies"]
        .as_array()
        .unwrap();
    assert!(
        deps.iter()
            .any(|d| d["node_id"].as_str() == Some("src/util.py::helper")),
        "main should depend on helper: {:?}",
        deps
    );
}

#[test]
fn dependencies_transitive_reach_is_exact_per_depth() {
    // a_fn → b_fn → c_fn → d_fn. Forward edges resolve to symbol nodes.
    // depth N must include exactly the first N hops — no more, no fewer.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();

    let at = |depth: &str| -> Vec<String> {
        let r = f.trace(&["dependencies", "a_fn", "--max-depth", depth, "--json"]);
        r.ok();
        let v = r.view();
        let mut ids = node_ids(&symbol(&v, "pkg/a.py::a_fn")["dependencies"]);
        ids.sort();
        ids
    };

    // Depth 1: only the direct dependency.
    assert_eq!(
        at("1"),
        vec!["pkg/b.py::b_fn".to_string()],
        "depth 1 must be direct-only"
    );
    // Depth 2: intermediate reach.
    assert_eq!(
        at("2"),
        vec!["pkg/b.py::b_fn".to_string(), "pkg/c.py::c_fn".to_string()],
        "depth 2 must reach exactly two hops"
    );
    // Depth 3 (== full chain length): full reach.
    assert_eq!(
        at("3"),
        vec![
            "pkg/b.py::b_fn".to_string(),
            "pkg/c.py::c_fn".to_string(),
            "pkg/d.py::d_fn".to_string()
        ],
        "depth 3 must reach the whole chain"
    );
    // Depth 9 (over-deep): identical to full reach — no phantom nodes, the
    // island never appears.
    assert_eq!(
        at("9"),
        at("3"),
        "over-deep traversal must not invent nodes"
    );
    assert!(
        !at("9").iter().any(|i| i.contains("lone")),
        "the unrelated island must never appear in a dependency chain"
    );
}

#[test]
fn dependencies_missing_arg_exits_2() {
    let f = standard_repo();
    let r = f.trace(&["dependencies"]);
    r.code_is(2);
    assert!(
        r.combined().contains("name a symbol, as `trace dependencies Parser`, or a file, as `trace dependencies --path src/parser.rs`."),
        "{}",
        r.combined()
    );
}

// ---------------------------------------------------------------------------
// downstream — transitive dependents, exact depth
// ---------------------------------------------------------------------------

#[test]
fn usages_symbol_mode_returns_dependents() {
    let f = standard_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["usages", "helper", "--json"]);
    r.ok();
    let v = r.view();
    let dependents = symbol(&v, "src/util.py::helper")["dependents"]
        .as_array()
        .unwrap();
    assert!(
        !dependents.is_empty(),
        "helper has a dependent (app.py imports it): {:?}",
        dependents
    );
}

#[test]
fn a_path_given_as_the_symbol_names_the_path_command() {
    let f = standard_repo();
    let r = f.trace(&["dependencies", "src/app.py"]);
    r.code_is(2);
    assert!(
        r.combined().contains("'src/app.py' is a path, not a symbol. Run trace dependencies --path src/app.py."),
        "a path names the --path command: {}",
        r.combined()
    );
}

#[test]
fn usages_transitive_reach_is_exact_per_depth() {
    // d_fn ← pkg.c ← pkg.b ← pkg.a. Reverse edges resolve to module nodes.
    // This is the case that exposed the dead-end-after-one-hop defect:
    // before the fix, depth 2/3/9 all returned only `module::pkg.c`.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();

    let at = |depth: &str| -> Vec<String> {
        let r = f.trace(&["usages", "d_fn", "--max-depth", depth, "--json"]);
        r.ok();
        let v = r.view();
        let mut ids = node_ids(&symbol(&v, "pkg/d.py::d_fn")["dependents"]);
        ids.sort();
        ids
    };

    assert_eq!(
        at("1"),
        vec!["module::pkg.c".to_string()],
        "depth 1 must be the direct dependent only"
    );
    assert_eq!(
        at("2"),
        vec!["module::pkg.b".to_string(), "module::pkg.c".to_string()],
        "depth 2 must climb exactly two hops"
    );
    assert_eq!(
        at("3"),
        vec![
            "module::pkg.a".to_string(),
            "module::pkg.b".to_string(),
            "module::pkg.c".to_string()
        ],
        "depth 3 must climb the whole chain"
    );
    assert_eq!(
        at("9"),
        at("3"),
        "over-deep traversal must not invent nodes"
    );
    assert!(
        !at("9").iter().any(|i| i.contains("lone")),
        "the unrelated island must never appear in a dependent chain"
    );
}

#[test]
fn usages_excludes_unrelated_symbol() {
    // Absence: the island has no dependents at any depth.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["usages", "lone_fn", "--max-depth", "9", "--json"]);
    r.ok();
    let v = r.view();
    let dependents = symbol(&v, "lone.py::lone_fn")["dependents"]
        .as_array()
        .unwrap();
    assert!(
        dependents.is_empty(),
        "lone_fn is imported by nobody; dependents must be empty: {:?}",
        dependents
    );
}

#[test]
fn usages_missing_arg_exits_2() {
    let f = standard_repo();
    let r = f.trace(&["usages"]);
    r.code_is(2);
    assert!(
        r.combined().contains("name a symbol, as `trace usages Parser`, or a file, as `trace usages --path src/parser.rs`."),
        "{}",
        r.combined()
    );
}

/// Reverse queries served from the reverse-edge index must return the same
/// complete set a full edge-list scan would. This fan-in fixture has one
/// target (`core_fn` in `pkg/core.py`) imported and called by five distinct
/// modules; the reverse-dependent set is therefore exactly those five module
/// nodes — no fewer (a dropped bucket entry would lose one), no more (a
/// mis-keyed entry would add an unrelated one), and the island module that
/// imports nothing internal must be absent. Pinning the exact, complete set
/// is the black-box equivalent of "the index agrees with the scan."
#[test]
fn reverse_query_returns_complete_dependent_set() {
    let f = Fixture::new();
    f.write("pkg/__init__.py", "");
    f.write("pkg/core.py", "def core_fn(x):\n    return x + 1\n");
    for name in ["one", "two", "three", "four", "five"] {
        f.write(
            &format!("pkg/{name}.py"),
            &format!("from pkg.core import core_fn\n\ndef {name}_fn(x):\n    return core_fn(x)\n"),
        );
    }
    // Island: imports nothing internal, depends on nobody in the chain. Must
    // never surface as a dependent of core_fn.
    f.write("pkg/island.py", "def island_fn():\n    return 0\n");
    f.commit("fan-in repo");
    f.trace(&["cache", "build", "."]).ok();

    let r = f.trace(&["usages", "core_fn", "--max-depth", "1", "--json"]);
    r.ok();
    let v = r.view();
    let mut dependents = node_ids(&symbol(&v, "pkg/core.py::core_fn")["dependents"]);
    dependents.sort();
    let mut expected = vec![
        "module::pkg.one".to_string(),
        "module::pkg.two".to_string(),
        "module::pkg.three".to_string(),
        "module::pkg.four".to_string(),
        "module::pkg.five".to_string(),
    ];
    expected.sort();
    assert_eq!(
        dependents, expected,
        "reverse-index dependent set must be exactly the five importing \
         modules — the same complete set a full edge scan returns"
    );

    // callers (reference-edge reverse index) must surface all five use sites
    // and never the island.
    let cr = f.trace(&["callers", "core_fn", "--json"]);
    cr.ok();
    let cv = cr.view();
    let callers = symbol(&cv, "pkg/core.py::core_fn")["callers"]
        .as_array()
        .expect("core_fn callers array must exist");
    let caller_files: std::collections::BTreeSet<&str> = callers
        .iter()
        .filter_map(|c| c["source_file"].as_str())
        .collect();
    for name in ["one", "two", "three", "four", "five"] {
        assert!(
            caller_files.contains(format!("pkg/{name}.py").as_str()),
            "callers (reference reverse index) dropped a use site in pkg/{name}.py; \
             got {caller_files:?}"
        );
    }
    assert!(
        !caller_files.contains("pkg/island.py"),
        "the island must never appear as a caller of core_fn: {caller_files:?}"
    );
}

// ---------------------------------------------------------------------------
// edge confidence
// ---------------------------------------------------------------------------

#[test]
fn callers_reports_confidence_classes() {
    // One fixture, two confidence classes on reference rows (callers now
    // returns use sites, so the classes are reference-edge confidences):
    //   * clean.py: imports `only_here` from `uniq` and calls it — the
    //     candidate lives in an imported file → EXTRACTED.
    //   * sole.py: calls `rare_unique_name` with no import context at
    //     all; the name uniquely identifies one declaration globally →
    //     INFERRED.
    let f = Fixture::new();
    f.write("uniq.py", "def only_here():\n    return 1\n");
    f.write(
        "clean.py",
        "from uniq import only_here\n\ndef use():\n    return only_here()\n",
    );
    f.write("target.py", "def rare_unique_name():\n    return 1\n");
    f.write("sole.py", "def u():\n    return rare_unique_name()\n");
    f.commit("confidence repo");
    f.trace(&["cache", "build", "."]).ok();

    let r = f.trace(&["callers", "only_here", "--json"]);
    r.ok();
    let v = r.view();
    let callers = symbol(&v, "uniq.py::only_here")["callers"]
        .as_array()
        .unwrap();
    assert_eq!(callers.len(), 1, "only_here has one caller: {:?}", callers);
    assert_eq!(
        callers[0]["confidence"].as_str(),
        Some("EXTRACTED"),
        "resolvable module+symbol import must be EXTRACTED: {:?}",
        callers[0]
    );

    let r = f.trace(&["callers", "rare_unique_name", "--json"]);
    r.ok();
    let v = r.view();
    let callers = symbol(&v, "target.py::rare_unique_name")["callers"]
        .as_array()
        .unwrap();
    assert_eq!(callers.len(), 1, "rare has one caller: {:?}", callers);
    assert_eq!(
        callers[0]["confidence"].as_str(),
        Some("INFERRED"),
        "uniquely-named ref with no import context must be INFERRED: {:?}",
        callers[0]
    );
}

// ---------------------------------------------------------------------------
// path mode — exact centrality / coupling ordering
// ---------------------------------------------------------------------------

#[test]
fn usages_path_mode_ranks_central_nodes_exactly() {
    // In the chain a→b→c→d, the most-depended-on symbol is d_fn (3 transitive
    // dependents), then c_fn (2), then b_fn (1). a_fn has 0 dependents and
    // must not rank. Exact ordering — not "is an array".
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["usages", "--path", ".", "--json"]);
    r.ok();
    let v = r.view();
    assert_eq!(v["mode"], "path");
    let rows = v["results"].as_array().unwrap();

    let triples: Vec<(String, i64, i64)> = rows
        .iter()
        .map(|x| {
            (
                x["node_id"].as_str().unwrap().to_string(),
                x["rank"].as_i64().unwrap(),
                x["transitive_dependents"].as_i64().unwrap(),
            )
        })
        .collect();

    assert_eq!(
        triples,
        vec![
            ("pkg/d.py::d_fn".to_string(), 1, 3),
            ("pkg/c.py::c_fn".to_string(), 2, 2),
            ("pkg/b.py::b_fn".to_string(), 3, 1),
        ],
        "centrality ranking must be exactly d_fn > c_fn > b_fn by \
         transitive dependents; got {:?}",
        triples
    );
    // a_fn is a leaf importer with no dependents — it must not rank.
    assert!(
        !triples.iter().any(|(id, _, _)| id == "pkg/a.py::a_fn"),
        "a_fn has no dependents and must not appear: {:?}",
        triples
    );
}

#[test]
fn dependencies_path_mode_ranks_high_coupling_nodes_exactly() {
    // Highest fan-out (transitive dependencies): pkg.a (3) > pkg.b (2) >
    // pkg.c (1). pkg.d depends on nothing internal and must not rank.
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["dependencies", "--path", ".", "--json"]);
    r.ok();
    let v = r.view();
    assert_eq!(v["mode"], "path");
    let rows = v["results"].as_array().unwrap();

    let triples: Vec<(String, i64, i64)> = rows
        .iter()
        .map(|x| {
            (
                x["node_id"].as_str().unwrap().to_string(),
                x["rank"].as_i64().unwrap(),
                x["transitive_dependencies"].as_i64().unwrap(),
            )
        })
        .collect();

    assert_eq!(
        triples,
        vec![
            ("module::pkg.a".to_string(), 1, 3),
            ("module::pkg.b".to_string(), 2, 2),
            ("module::pkg.c".to_string(), 3, 1),
        ],
        "coupling ranking must be exactly pkg.a > pkg.b > pkg.c by \
         transitive dependencies; got {:?}",
        triples
    );
    assert!(
        !triples.iter().any(|(id, _, _)| id == "module::pkg.d"),
        "pkg.d has no internal dependencies and must not appear: {:?}",
        triples
    );
}

#[test]
fn path_mode_scopes_ranked_subjects_without_scoping_reach() {
    let f = Fixture::new();
    f.write("scoped/__init__.py", "");
    f.write("outside/__init__.py", "");
    f.write("outside/core.py", "def core_fn(x):\n    return x + 1\n");
    f.write(
        "outside/mid.py",
        "from outside.core import core_fn\n\ndef mid_fn(x):\n    return core_fn(x)\n",
    );
    f.write(
        "scoped/entry.py",
        "from outside.mid import mid_fn\n\ndef entry_fn(x):\n    return mid_fn(x)\n",
    );
    f.write("scoped/base.py", "def base_fn(x):\n    return x + 1\n");
    f.write(
        "outside/consumer.py",
        "from scoped.base import base_fn\n\ndef consumer_fn(x):\n    return base_fn(x)\n",
    );
    f.write(
        "outside/top.py",
        "from outside.consumer import consumer_fn\n\ndef top_fn(x):\n    return consumer_fn(x)\n",
    );
    f.commit("cross-scope chains");
    f.trace(&["cache", "build", "."]).ok();

    let dependencies = f.trace(&["dependencies", "--path", "scoped", "--json"]);
    dependencies.ok();
    let dependency_view = dependencies.view();
    let dependency_rows = dependency_view["results"]
        .as_array()
        .expect("dependencies results must be rows");
    assert_eq!(
        dependency_rows.len(),
        1,
        "only scoped files with dependencies may rank: {dependency_rows:?}"
    );
    assert_eq!(dependency_rows[0]["node_id"], "module::scoped.entry");
    assert_eq!(dependency_rows[0]["direct_dependencies"], 1);
    assert_eq!(
        dependency_rows[0]["transitive_dependencies"], 2,
        "the scoped entry must keep its reach through outside/mid.py to outside/core.py"
    );

    let file_dependencies = f.trace(&["dependencies", "--path", "scoped/entry.py", "--json"]);
    file_dependencies.ok();
    let file_view = file_dependencies.view();
    let file_rows = file_view["results"]
        .as_array()
        .expect("file-scoped dependencies results must be rows");
    assert_eq!(
        file_rows.len(),
        1,
        "a file scope must select only that file"
    );
    assert_eq!(file_rows[0]["node_id"], "module::scoped.entry");
    assert_eq!(file_rows[0]["transitive_dependencies"], 2);

    let usages = f.trace(&["usages", "--path", "scoped", "--json"]);
    usages.ok();
    let usage_view = usages.view();
    let usage_rows = usage_view["results"]
        .as_array()
        .expect("usages results must be rows");
    assert_eq!(
        usage_rows.len(),
        1,
        "only scoped files with dependents may rank: {usage_rows:?}"
    );
    assert_eq!(usage_rows[0]["node_id"], "scoped/base.py::base_fn");
    assert_eq!(usage_rows[0]["direct_dependents"], 1);
    assert_eq!(
        usage_rows[0]["transitive_dependents"], 2,
        "the scoped base must keep its reach through outside/consumer.py to outside/top.py"
    );
}

#[test]
fn path_mode_outside_root_uses_unscoped_ranking() {
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();

    let outside = std::env::temp_dir().join(format!(
        "trace-reach-outside-root-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("outside.py"), "def outside():\n    return 0\n").unwrap();
    symlink(&outside, f.root.join("outside-link")).unwrap();

    let expected = f.trace(&["usages", "--path", ".", "--json"]);
    expected.ok();
    let run = f.trace(&["usages", "--path", "outside-link", "--json"]);

    let _ = fs::remove_file(f.root.join("outside-link"));
    let _ = fs::remove_dir_all(&outside);

    run.ok();
    assert_eq!(
        run.view()["results"],
        expected.view()["results"],
        "a path that canonicalizes outside the repository keeps the repository-wide ranking"
    );
}

#[test]
fn path_mode_uses_the_repository_containing_the_requested_path() {
    let f = standard_repo();
    let other = chain_repo();
    let expected = other.trace(&["usages", "--path", ".", "--json"]);
    expected.ok();
    let path = other.root.to_string_lossy().to_string();

    let run = f.trace(&["usages", "--path", &path, "--json"]);

    run.ok();
    assert_eq!(
        run.view()["results"],
        expected.view()["results"],
        "--path must rank the repository containing the requested path"
    );
}

#[test]
fn missing_path_mode_uses_the_repository_wide_ranking() {
    let f = chain_repo();
    let expected = f.trace(&["usages", "--path", ".", "--json"]);
    expected.ok();

    let run = f.trace(&["usages", "--path", "missing", "--json"]);

    run.ok();
    assert_eq!(
        run.view()["results"],
        expected.view()["results"],
        "a missing --path must not suppress the repository-wide ranking"
    );
}

#[test]
fn usages_path_mode_ranks_every_subject_before_limiting() {
    let f = Fixture::new();
    f.write("root.py", "def root_fn(x):\n    return x + 1\n");
    f.write(
        "hub.py",
        "from root import root_fn\n\ndef hub_fn(x):\n    return root_fn(x)\n",
    );
    for n in 0..7 {
        f.write(
            &format!("leaf_{n}.py"),
            &format!("from hub import hub_fn\n\ndef leaf_{n}_fn(x):\n    return hub_fn(x)\n"),
        );
    }
    for distractor in 0..4 {
        f.write(
            &format!("distractor_{distractor}.py"),
            &format!("def distractor_{distractor}_fn(x):\n    return x + 1\n"),
        );
        for caller in 0..2 {
            f.write(
                &format!("caller_{distractor}_{caller}.py"),
                &format!(
                    "from distractor_{distractor} import distractor_{distractor}_fn\n\ndef caller_{distractor}_{caller}_fn(x):\n    return distractor_{distractor}_fn(x)\n"
                ),
            );
        }
    }
    f.commit("low-direct high-transitive root");
    f.trace(&["cache", "build", "."]).ok();

    let r = f.trace(&["usages", "--path", ".", "--limit", "1", "--json"]);
    r.ok();
    let v = r.view();
    let rows = v["results"]
        .as_array()
        .expect("usages results must be rows");
    assert_eq!(
        rows.len(),
        1,
        "limit must apply after exact ranking: {rows:?}"
    );
    assert_eq!(
        rows[0]["node_id"], "root.py::root_fn",
        "root_fn has only one direct dependent but reaches hub plus seven leaves"
    );
    assert_eq!(rows[0]["direct_dependents"], 1);
    assert_eq!(rows[0]["transitive_dependents"], 8);
}

#[test]
fn usages_path_mode_respects_limit() {
    let f = chain_repo();
    f.trace(&["cache", "build", "."]).ok();
    let r = f.trace(&["usages", "--path", ".", "--limit", "1", "--json"]);
    r.ok();
    let v = r.view();
    let rows = v["results"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "--limit 1 must cap results: {:?}", rows);
    // The single survivor must be the top-ranked one (d_fn), not an
    // arbitrary node.
    assert_eq!(
        rows[0]["node_id"].as_str(),
        Some("pkg/d.py::d_fn"),
        "limit must keep the highest-centrality node: {:?}",
        rows[0]
    );
}

#[test]
fn path_mode_matches_exact_reach_oracle_beyond_thirty_subjects() {
    let f = Fixture::new();
    f.write("scope/__init__.py", "");
    f.write("outside/__init__.py", "");

    let scoped: Vec<String> = (0..34).map(|n| format!("scope/n{n:02}.py")).collect();
    let outside = [
        "outside/a.py".to_string(),
        "outside/b.py".to_string(),
        "outside/c.py".to_string(),
        "outside/d.py".to_string(),
    ];
    let mut written_edges: Vec<(String, String)> = (0..34)
        .map(|n| (scoped[n].clone(), scoped[(n + 1) % 34].clone()))
        .collect();

    // n00 -> n01/n02 -> n03 is a diamond. The repeated n04 -> n05 import
    // must still be one stored graph edge, as the relations index promises.
    written_edges.extend([
        (scoped[0].clone(), scoped[2].clone()),
        (scoped[1].clone(), scoped[3].clone()),
        (scoped[4].clone(), scoped[5].clone()),
        (scoped[10].clone(), outside[0].clone()),
        (outside[0].clone(), outside[1].clone()),
        (outside[1].clone(), scoped[11].clone()),
        (outside[2].clone(), scoped[12].clone()),
        (outside[3].clone(), outside[2].clone()),
    ]);

    let mut imports: HashMap<String, Vec<String>> = HashMap::new();
    for (source, target) in &written_edges {
        imports
            .entry(source.clone())
            .or_default()
            .push(target.clone());
    }
    for file in scoped.iter().chain(outside.iter()) {
        let stem = file
            .rsplit_once('/')
            .map(|(_, name)| name)
            .unwrap()
            .trim_end_matches(".py");
        let mut source = String::new();
        for target in imports.get(file).into_iter().flatten() {
            let target_module = target.trim_end_matches(".py").replace('/', ".");
            let target_stem = target
                .rsplit_once('/')
                .map(|(_, name)| name)
                .unwrap()
                .trim_end_matches(".py");
            source.push_str(&format!("from {target_module} import {target_stem}_fn\n"));
        }
        source.push_str(&format!("\ndef {stem}_fn():\n    return 0\n"));
        f.write(file, &source);
    }
    f.commit("exact reach graph");
    f.trace(&["cache", "build", "."]).ok();

    let mut graph_edges = written_edges;
    graph_edges.sort();
    graph_edges.dedup();

    for (command, direct_key, transitive_key, follows_imports) in [
        (
            "dependencies",
            "direct_dependencies",
            "transitive_dependencies",
            true,
        ),
        (
            "usages",
            "direct_dependents",
            "transitive_dependents",
            false,
        ),
    ] {
        let mut adjacency: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut direct: HashMap<&str, i64> = HashMap::new();
        for (importer, imported) in &graph_edges {
            let (subject, next) = if follows_imports {
                (importer.as_str(), imported.as_str())
            } else {
                (imported.as_str(), importer.as_str())
            };
            adjacency.entry(subject).or_default().push(next);
            *direct.entry(subject).or_insert(0) += 1;
        }

        for depth in [1i64, 2, 4, i64::MAX] {
            let mut expected: Vec<(String, i64, i64)> = direct
                .iter()
                .filter(|(file, _)| file.starts_with("scope/"))
                .map(|(file, edge_count)| {
                    let mut seen = HashSet::from([*file]);
                    let mut frontier = VecDeque::from([(*file, 0i64)]);
                    while let Some((current, current_depth)) = frontier.pop_front() {
                        if current_depth >= depth {
                            continue;
                        }
                        for next in adjacency.get(current).into_iter().flatten() {
                            if seen.insert(*next) {
                                frontier.push_back((*next, current_depth + 1));
                            }
                        }
                    }
                    (file.to_string(), *edge_count, (seen.len() - 1) as i64)
                })
                .collect();
            expected.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.0.cmp(&a.0))
            });
            let expected: Vec<(String, i64, i64, i64, String)> = expected
                .into_iter()
                .enumerate()
                .map(|(index, (file, direct, transitive))| {
                    let node_id = if follows_imports {
                        format!("module::{}", file.trim_end_matches(".py").replace('/', "."))
                    } else {
                        let stem = file
                            .rsplit_once('/')
                            .map(|(_, name)| name)
                            .unwrap()
                            .trim_end_matches(".py");
                        format!("{file}::{stem}_fn")
                    };
                    (file, direct, transitive, (index + 1) as i64, node_id)
                })
                .collect();

            for worker_count in ["1", "4"] {
                let depth_arg = depth.to_string();
                let r = f.trace_env(
                    &[
                        command, "--path", "scope", "--max-depth", &depth_arg, "--limit", "100",
                        "--json",
                    ],
                    &[("RAYON_NUM_THREADS", worker_count)],
                );
                r.ok();
                let v = r.view();
                let actual: Vec<(String, i64, i64, i64, String)> = v["results"]
                    .as_array()
                    .expect("path-mode results must be rows")
                    .iter()
                    .map(|row| {
                        (
                            row["source_file"].as_str().unwrap().to_string(),
                            row[direct_key].as_i64().unwrap(),
                            row[transitive_key].as_i64().unwrap(),
                            row["rank"].as_i64().unwrap(),
                            row["node_id"].as_str().unwrap().to_string(),
                        )
                    })
                    .collect();
                assert_eq!(
                    actual, expected,
                    "{command} depth {depth} with {worker_count} workers must match the complete independent BFS oracle"
                );
            }
        }
    }
}

#[test]
fn stats_reports_directory_import_counts_and_annotations() {
    let f = Fixture::new();
    f.write("pain/a.ts", "export class PainA {}\n");
    f.write("pain/b.ts", "export class PainB {}\n");
    for name in ["one", "two", "three"] {
        f.write(
            &format!("outside/{name}.ts"),
            &format!("import {{ PainA }} from '../pain/a';\nexport const {name} = PainA;\n"),
        );
    }
    f.write("useless/i.ts", "export interface I { run(): void }\n");
    f.write("useless/base.ts", "export abstract class Base {}\n");
    f.write(
        "useless/use.ts",
        "import { One } from '../other/one';\nimport { Two } from '../other/two';\nimport { Three } from '../other/three';\nexport const use = [One, Two, Three];\n",
    );
    for name in ["one", "two", "three"] {
        let type_name = format!("{}{}", &name[0..1].to_uppercase(), &name[1..]);
        f.write(
            &format!("other/{name}.ts"),
            &format!("export class {type_name} {{}}\n"),
        );
    }
    f.write("balanced/concrete.ts", "export class Concrete {}\n");
    f.write(
        "balanced/contract.ts",
        "export interface Contract { run(): void }\n",
    );
    f.write(
        "balanced/use.ts",
        "import { One } from '../other/one';\nexport const use = One;\n",
    );
    f.write(
        "outside/balanced.ts",
        "import { Concrete } from '../balanced/concrete';\nexport const balanced = Concrete;\n",
    );
    f.write("empty/a.ts", "export class Empty {}\n");
    f.write("no-types/view.ts", "export function View() {}\n");
    f.write(
        "no-types/props.ts",
        "export interface Props { a: string }\n",
    );
    f.write(
        "no-types/use.ts",
        "import { One } from '../other/one';\nexport const use = One;\n",
    );
    f.write(
        "same/a.ts",
        "import { B } from './b';\nexport const A = B;\n",
    );
    f.write("same/b.ts", "export const B = 1;\n");
    f.write("parent/nested/item.ts", "export class Nested {}\n");
    f.write("target/a.ts", "export class TargetA {}\n");
    f.write("target/b.ts", "export class TargetB {}\n");
    f.write(
        "one-target/use.ts",
        "import { TargetA } from '../target/a';\nimport { TargetB } from '../target/b';\nexport const use = [TargetA, TargetB];\n",
    );
    f.write(
        "two-target/first.ts",
        "import { TargetA } from '../target/a';\nexport const first = TargetA;\n",
    );
    f.write(
        "two-target/second.ts",
        "import { TargetA } from '../target/a';\nexport const second = TargetA;\n",
    );
    f.write("ambiguous/one.ts", "export class Shared {}\n");
    f.write("ambiguous/two.ts", "export class Shared {}\n");
    f.write(
        "ambiguous/use.ts",
        "import { Shared } from 'shared';\nexport const use = Shared;\n",
    );
    f.write(
        "decorated/service.ts",
        "@Injectable()\nexport class Service {}\n",
    );
    f.commit("directory metrics");

    let json = f.trace(&["stats", ".", "--json"]);
    json.ok();
    let document = json.json();
    let directories = &document["context"]["directories"];
    // `imported_by` and `imports` count distinct files outside the directory.
    assert_eq!(directories["pain/"]["files"], 2);
    assert_eq!(directories["pain/"]["imported_by"], 3);
    assert_eq!(directories["pain/"]["imports"], 0);
    assert_eq!(directories["useless/"]["imported_by"], 0);
    assert_eq!(directories["useless/"]["imports"], 3);
    assert_eq!(
        directories["useless/"]["imported_directories"],
        serde_json::json!(["other/"])
    );
    assert_eq!(directories["balanced/"]["imported_by"], 1);
    assert_eq!(directories["balanced/"]["imports"], 1);
    assert_eq!(directories["empty/"]["imported_by"], 0);
    assert_eq!(directories["empty/"]["imports"], 0);
    // An import between two files of one directory counts for neither side.
    assert_eq!(directories["same/"]["imported_by"], 0);
    assert_eq!(directories["same/"]["imports"], 0);
    assert!(directories["parent/"].is_null());
    assert_eq!(directories["parent/nested/"]["files"], 1);
    assert_eq!(directories["one-target/"]["imports"], 2);
    assert_eq!(directories["target/"]["imported_by"], 3);
    // An ambiguous import resolves to no file, so it counts for nothing.
    assert_eq!(directories["ambiguous/"]["imports"], 0);
    assert_eq!(directories["decorated/"]["annotations"]["Injectable"], 1);
    assert_eq!(document["counts"]["directories"].as_i64(), Some(14));
    for retired in ["types", "abstract_types", "afferent", "efferent", "distance", "zone"] {
        assert!(directories["pain/"][retired].is_null(), "{retired} is retired");
    }

    let text = f.trace(&["stats", "."]);
    text.ok();
    let pain = text.stdout.rfind("pain/").unwrap();
    let balanced = text.stdout.rfind("balanced/").unwrap();
    assert!(
        pain < balanced,
        "the most imported directories sort first:\n{}",
        text.stdout
    );
    assert!(text.stdout.contains("Injectable×1"), "{}", text.stdout);
    assert!(
        text.stdout
            .lines()
            .any(|line| line.contains("empty/") && line.contains("-")),
        "{}",
        text.stdout
    );
}

#[test]
fn listing_freshness_covers_directory_index_and_ignore_changes() {
    let f = Fixture::new();
    f.write(
        "importer.ts",
        "import { Value } from './root';\nexport const value = Value;\n",
    );
    f.write("gone/value.ts", "export const Value = 1;\n");
    f.write(".gitignore", "*.hidden\nignored/\n");
    f.commit("seed");
    f.trace(&["info", "importer.ts", "--json"]).ok();

    f.write("root.ts", "export const Value = 2;\n");
    f.trace(&["info", "importer.ts", "--json"]).ok();

    std::fs::create_dir(f.root.join("empty")).unwrap();
    f.trace(&["info", "importer.ts", "--json"]).ok();
    f.write("empty/value.ts", "export const Value = 3;\n");
    f.trace(&["info", "importer.ts", "--json"]).ok();

    f.git(&["rm", "-r", "gone"]);
    f.trace(&["info", "importer.ts", "--json"]).ok();

    f.write("tracked.hidden", "export const Value = 4;\n");
    f.git(&["add", "-f", "tracked.hidden"]);
    f.trace(&["info", "importer.ts", "--json"]).ok();

    f.write("exposed.hidden", "export const Value = 5;\n");
    f.write(".gitignore", "ignored/\n");
    f.trace(&["info", "importer.ts", "--json"]).ok();

    std::fs::create_dir(f.root.join("ignored")).unwrap();
    f.trace(&["context", "importer.ts", "--no-record"]).ok();
    std::thread::sleep(std::time::Duration::from_secs(2));
    f.trace(&["context", "importer.ts", "--no-record"]).ok();
    f.write("ignored/output.ts", "export const Value = 6;\n");
    let after_ignored = f.trace_env(
        &["context", "importer.ts", "--no-record"],
        &[("TRACE_TIMING", "1")],
    );
    after_ignored.ok();
    assert!(
        !after_ignored.stderr.contains("ls-files"),
        "{}",
        after_ignored.stderr
    );
}

// ---------------------------------------------------------------------------
// trace api
// ---------------------------------------------------------------------------

/// One file per extracted language and the ctags fallback, each with rows at
/// every visibility its language has.
fn api_repo() -> Fixture {
    let f = Fixture::new();
    f.write(
        "lib.rs",
        concat!(
            "//! Shapes and their areas. Drawn on demand.\n",
            "pub struct Shape { pub side: u32, hidden: u32 }\n",
            "struct Inner;\n",
            "impl Shape { pub fn area(&self) -> u32 { 0 } fn helper(&self) {} }\n",
            "impl Inner { pub fn noop(&self) {} }\n",
            "pub trait Draw { fn draw(&self); }\n",
            "impl Draw for Shape { fn draw(&self) {} }\n",
            "pub enum Mode { On, Off }\n",
            "pub(crate) fn shared() {}\n",
            "pub use crate::other::Thing;\n",
        ),
    );
    f.write(
        "box.ts",
        concat!(
            "export interface Shape { side: number; area(): number; }\n",
            "export class Box { open(): void {} protected seal(): void {} private peek(): void {} }\n",
            "function local(): void {}\n",
            "function hidden(): void {}\n",
            "export default { local };\n",
        ),
    );
    f.write("index.ts", "export { Box } from './box';\n");
    f.write(
        "lib.go",
        "package lib\n\ntype Shape struct{}\n\nfunc (s Shape) Area() int { return 0 }\n\nfunc (s Shape) area() int { return 0 }\n\ntype inner struct{}\n\nfunc (i inner) Area() int { return 0 }\n\nfunc Open() {}\n",
    );
    f.write(
        "Lib.java",
        "public class Lib {\n  public void open() {}\n  void pkg() {}\n  protected void prot() {}\n  private void priv() {}\n}\ninterface Hidden { void run(); }\n",
    );
    f.write(
        "shape.php",
        "<?php\nclass Shape {\n  public function area() {}\n  protected function scale() {}\n  private function cache() {}\n  function plain() {}\n}\n",
    );
    f.write(
        "shape.py",
        "# Copyright 2026 Acme. All rights reserved.\n\n\"\"\"Opens shapes. Second sentence.\"\"\"\n\ndef open():\n    pass\n\ndef _hidden():\n    pass\n\nclass Shape:\n    def area(self):\n        pass\n\n    def _scale(self):\n        pass\n",
    );
    f.write("pkg/core.py", "def start():\n    pass\n");
    f.write("pkg/__init__.py", "from .core import start\n");
    f.write("shape.rb", "class Shape\n  def area\n  end\n\n  private\n\n  def cache\n  end\nend\n");
    f.write("lib.c", "int open(void) { return 0; }\nstatic int hidden(void) { return 1; }\n");
    f.write("lib.h", "static inline int helper(void) { return 2; }\nint open(void);\n");
    f.write("util.sh", "#!/usr/bin/env bash\n\nalpha() {\n    return 1\n}\n");
    f.commit("api");
    f
}

/// Each listed file's row names at `visibility`, sorted.
fn api_names(f: &Fixture, visibility: &str) -> HashMap<String, Vec<String>> {
    let v = f.trace(&["api", ".", "--visibility", visibility, "--json"]).json();
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for row in v["results"].as_array().unwrap() {
        let file = row["file"].as_str().unwrap().trim_start_matches("./").to_string();
        names.entry(file).or_default().push(row["name"].as_str().unwrap().to_string());
    }
    for listed in names.values_mut() {
        listed.sort();
    }
    names
}

#[test]
fn api_lists_each_languages_public_rows_and_re_exports() {
    let f = api_repo();
    let public = api_names(&f, "public");
    let expected: &[(&str, &[&str])] = &[
        ("lib.rs", &["Draw", "Mode", "Off", "On", "Shape", "Shape", "Shape", "Thing", "area", "draw", "draw", "side"]),
        ("box.ts", &["Box", "Shape", "area", "local", "open", "side"]),
        ("index.ts", &["./box"]),
        ("lib.go", &["Area", "Open", "Shape", "lib"]),
        ("Lib.java", &["Lib", "open"]),
        ("shape.php", &["Shape", "area", "plain"]),
        ("shape.py", &["Shape", "area", "open"]),
        ("pkg/core.py", &["start"]),
        ("pkg/__init__.py", &["start"]),
        ("shape.rb", &["Shape", "area"]),
        ("lib.c", &["open"]),
        ("lib.h", &["open"]),
        ("util.sh", &["alpha"]),
    ];
    for (file, names) in expected {
        assert_eq!(public.get(*file).map(Vec::as_slice), Some(&names.iter().map(|name| name.to_string()).collect::<Vec<_>>()[..]), "{file}: {public:?}");
    }
    assert_eq!(public.len(), expected.len(), "a file with no public rows is left out: {public:?}");
}

/// The rows `wider` lists in `file` beyond what `narrower` lists, sorted.
fn added_rows(narrower: &HashMap<String, Vec<String>>, wider: &HashMap<String, Vec<String>>, file: &str) -> Vec<String> {
    let mut rows = wider.get(file).cloned().unwrap_or_default();
    for name in narrower.get(file).into_iter().flatten() {
        let at = rows.iter().position(|row| row == name).unwrap_or_else(|| panic!("{file} lost {name}: {wider:?}"));
        rows.remove(at);
    }
    rows
}

/// `internal` adds what a language keeps inside its module or package;
/// `protected` and `private` members are left to `all`.
#[test]
fn api_internal_adds_what_the_language_keeps_inside_its_module() {
    let f = api_repo();
    let (public, internal, all) = (api_names(&f, "public"), api_names(&f, "internal"), api_names(&f, "all"));
    let added = |file: &str| added_rows(&public, &internal, file);
    assert_eq!(added("lib.rs"), ["shared"]);
    assert!(added("box.ts").is_empty(), "a protected member is not internal: {internal:?}");
    assert_eq!(added("lib.go"), ["Area", "area", "inner"]);
    assert_eq!(added("Lib.java"), ["Hidden", "pkg", "run"]);
    assert!(added("shape.php").is_empty(), "a protected member is not internal: {internal:?}");
    assert_eq!(added("shape.py"), ["_hidden", "_scale"]);
    assert!(added("shape.rb").is_empty(), "a Ruby private method is not internal: {internal:?}");
    assert_eq!(added("lib.h"), ["helper"]);
    assert!(added("lib.c").is_empty(), "a .c file's static stays in its file: {internal:?}");
    for (file, hidden) in [("lib.rs", "helper"), ("box.ts", "peek"), ("box.ts", "seal"), ("box.ts", "hidden"), ("Lib.java", "priv"), ("Lib.java", "prot"), ("shape.php", "cache"), ("shape.php", "scale"), ("lib.c", "hidden"), ("shape.rb", "cache"), ("shape.rb", "private")] {
        assert!(!internal[file].contains(&hidden.to_string()), "{file} {hidden}: {internal:?}");
        assert!(all[file].contains(&hidden.to_string()), "{file} {hidden}: {all:?}");
    }
}

/// An author's mark narrows a declaration to `internal` in every language:
/// an attribute, annotation, or decorator named `Internal`, Rust's
/// `#[doc(hidden)]`, an `@internal` doc tag, and Ruby's `@api private`,
/// above the declaration or on its own line. A marked type takes its
/// members with it, a Rust `impl` and a Go method included; prose that
/// mentions `@internal` marks nothing; and a mark never widens a private
/// member.
#[test]
fn api_internal_follows_the_authors_internal_marks() {
    let f = Fixture::new();
    f.write(
        "Access.php",
        "<?php\n#[Internal]\nfinal class Hidden\n{\n    public function run(): void {}\n}\n\nfinal class Access\n{\n    public function grant(): void {}\n\n    #[\\JetBrains\\PhpStorm\\Internal]\n    public function rebuild(): void {}\n\n    /** @internal Only the importer calls this. */\n    public function rawRows(): array { return []; }\n\n    #[Internal]\n    private function log(): void {}\n\n    public function contact(): string { return 'ops@internal.example'; }\n}\n\n/**\n * Unlike classes marked #[Internal], this one is public.\n */\nfinal class Service\n{\n    public function serve(): void {}\n}\n",
    );
    f.write("Access.java", "public class Access {\n  public void grant() {}\n  @ApiStatus.Internal\n  public void rebuild() {}\n  /**\n   * Raw rows.\n   * @internal\n   */\n  public void rawRows() {}\n}\n");
    f.write(
        "access.ts",
        "export class Access {\n  grant(): void {}\n  @Internal()\n  rebuild(): void {}\n  /** @internal */\n  rawRows(): void {}\n  /** @internal */ inline(): void {}\n  // Shows how to call the @internal helpers\n  documented(): void {}\n}\n\n/** @internal */ export function sameLine(): void {}\n\n/** @internal */ export const hidden = 1; export const shown = hidden;\n\n/** @internal */ export const value = 1; export const inter = 2;\n\n/** @internal */\nexport { helper } from './helper';\n",
    );
    f.write(
        "access.py",
        "class Access:\n    def grant(self):\n        pass\n\n    @internal\n    def rebuild(self):\n        pass\n\n    def raw_rows(self):\n        \"\"\"Raw rows.\n\n        @internal\n        \"\"\"\n        pass\n\n\ndef plain(x):  # noqa\n    if x:\n        \"\"\"@internal\"\"\"\n    return x\n\n\ndef shown():\n    \"\"\"Calls the @internal helpers.\"\"\"\n",
    );
    f.write(
        "lib.rs",
        "pub fn grant() {}\n\n#[doc(hidden)]\npub fn rebuild() {}\n\n/// @internal\npub fn raw_rows() {}\n\n/// Unlike the helpers that are `#[doc(hidden)]`, this one is public.\npub fn documented() {}\n\n#[cfg(any(test, internal))]\npub fn gated() {}\n\n#[doc(hidden)] pub fn a2() {} pub fn b2() {}\n\n#[doc(hidden)]\npub mod __private {\n    pub fn helper() {}\n}\n\n#[doc(hidden)]\npub use crate::helpers::Support;\n\n#[doc(hidden)]\npub struct Hidden;\n\nimpl Hidden {\n    pub fn new() -> Self {\n        Hidden\n    }\n}\n\nimpl std::fmt::Display for Hidden {\n    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {\n        Ok(())\n    }\n}\n",
    );
    f.write(
        "access.go",
        "package access\n\nfunc Grant() {}\n\n// @internal\nfunc RawRows() {}\n\n// @internal\ntype Engine struct{}\n\nfunc (e *Engine) Start() {}\n\ntype Logger struct{}\n\nfunc (l *Logger) Print() {}\n\ntype Server struct{}\n\n// @internal\nfunc (s *Server) Logger() *Logger { return nil }\n",
    );
    f.write("access.rb", "class Access\n  def grant\n  end\n\n  # @api private\n  def raw_rows\n  end\nend\n");
    f.commit("marks");
    let (public, internal, all) = (api_names(&f, "public"), api_names(&f, "internal"), api_names(&f, "all"));
    let expected: &[(&str, &[&str], &[&str])] = &[
        ("Access.php", &["Access", "Service", "contact", "grant", "serve"], &["Hidden", "rawRows", "rebuild", "run"]),
        ("Access.java", &["Access", "grant"], &["rawRows", "rebuild"]),
        ("access.ts", &["Access", "documented", "grant", "inter", "shown"], &["./helper", "hidden", "inline", "rawRows", "rebuild", "sameLine", "value"]),
        ("access.py", &["Access", "grant", "plain", "shown"], &["raw_rows", "rebuild"]),
        ("lib.rs", &["b2", "documented", "gated", "grant"], &["Hidden", "Hidden", "Hidden", "Support", "__private", "a2", "fmt", "helper", "new", "raw_rows", "rebuild"]),
        ("access.go", &["Grant", "Logger", "Print", "Server", "access"], &["Engine", "Logger", "RawRows", "Start"]),
        ("access.rb", &["Access", "grant"], &["raw_rows"]),
    ];
    for (file, shown, marked) in expected {
        assert_eq!(public[*file], *shown, "{file}: {public:?}");
        assert_eq!(added_rows(&public, &internal, file), *marked, "{file}: {internal:?}");
    }
    assert!(!internal["Access.php"].contains(&"log".to_string()) && all["Access.php"].contains(&"log".to_string()), "a mark never widens a private member: {internal:?}");
}

/// `--output` writes each file's path and rows, with no line numbers or
/// facts, so a body edit leaves the file unchanged and a signature edit
/// changes one line.
#[test]
fn api_output_writes_only_what_the_api_says() {
    let f = Fixture::new();
    f.write("src/Shop/Cart.php", "<?php\n/** Holds what a buyer picked. */\n#[Entity]\nfinal class Cart\n{\n    public function total(int $tax): int\n    {\n        return $tax;\n    }\n\n    private function helper(): void {}\n}\n");
    f.commit("cart");
    let write = |name: &str| {
        let run = f.trace(&["api", "src", "-o", name]);
        run.ok();
        assert_eq!(run.stdout.lines().next(), Some(format!("wrote the API of 1 file to {name}").as_str()), "{}", run.stdout);
        std::fs::read_to_string(f.root.join(name)).unwrap()
    };
    let first = write("first.txt");
    assert_eq!(
        first,
        "src/Shop/Cart.php  — Holds what a buyer picked.\n  #[Entity]\n  final class Cart { … }\n    public function total(int $tax): int { … }\n"
    );
    f.write("src/Shop/Cart.php", "<?php\n/** Holds what a buyer picked. */\n#[Entity]\nfinal class Cart\n{\n\n    public function total(int $tax): int\n    {\n        $sum = $tax * 2;\n        return $sum;\n    }\n\n    private function helper(): void {}\n}\n");
    assert_eq!(write("second.txt"), first, "a body edit and shifted lines leave the API unchanged");
    f.write("src/Shop/Cart.php", "<?php\n/** Holds what a buyer picked. */\n#[Entity]\nfinal class Cart\n{\n    public function total(int $tax, bool $round): int\n    {\n        return $tax;\n    }\n}\n");
    assert_eq!(
        write("third.txt"),
        "src/Shop/Cart.php  — Holds what a buyer picked.\n  #[Entity]\n  final class Cart { … }\n    public function total(int $tax, bool $round): int { … }\n"
    );
    let json = f.trace(&["api", "src", "-o", "x.txt", "--json"]);
    assert_eq!(json.code, 2, "--output never combines with --json: {}", json.stderr);
}

/// `--revision` reads the files a commit holds, whatever the working tree
/// holds now, and an unknown revision or a path the commit lacks fails.
#[test]
fn api_revision_reads_the_files_a_commit_holds() {
    let f = Fixture::new();
    f.write("src/a.ts", "export function first(): void {}\n");
    f.commit("first");
    f.write("src/a.ts", "export function second(): void {}\n");
    f.write("src/b.ts", "export function added(): void {}\n");
    f.commit("second");
    std::fs::remove_file(f.root.join("src/a.ts")).unwrap();
    let names = |args: &[&str]| -> Vec<String> {
        let v = f.trace(&[&["api", "src", "--json"][..], args].concat()).json();
        v["results"].as_array().unwrap().iter().map(|row| row["name"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names(&["--revision", "HEAD~1"]), ["first"]);
    assert_eq!(names(&["--revision", "HEAD"]), ["second", "added"]);
    assert_eq!(names(&[]), ["added"], "the working tree is read without --revision");
    f.trace(&["api", "src", "--revision", "HEAD~1", "-o", "old.txt"]).ok();
    assert_eq!(std::fs::read_to_string(f.root.join("old.txt")).unwrap(), "src/a.ts\n  export function first(): void { … }\n");
    let unknown = f.trace(&["api", "src", "--revision", "no_such_ref_zzz"]);
    assert_eq!(unknown.code, 2, "{}", unknown.stderr);
    let missing = f.trace(&["api", "src/b.ts", "--revision", "HEAD~1"]);
    assert_eq!(missing.code, 2, "{}", missing.stderr);
    assert!(missing.stderr.contains("does not exist at HEAD~1"), "{}", missing.stderr);
    let imported = f.trace(&["api", "src", "--imported", "--revision", "HEAD"]);
    assert_eq!(imported.code, 2, "{}", imported.stderr);
}

/// On a clean tree the API written from the working tree and from HEAD are
/// the same file, `cloud.rs` beside `cloud/` included, which git orders
/// apart from a path-by-path listing. A file the budget collapses names the
/// command that lists it at the same revision.
#[test]
fn api_from_head_matches_the_clean_working_tree() {
    let f = Fixture::new();
    f.write("src/cloud.rs", "pub fn up() {}\n");
    f.write("src/cloud/drive.rs", "pub fn mount() {}\n");
    f.write("src/cloud-sync.rs", "pub fn sync() {}\n");
    f.write("src/a/b.rs", "pub fn deep() {}\n");
    std::os::unix::fs::symlink("cloud.rs", f.root.join("src/link.rs")).unwrap();
    for n in 0..300 {
        f.write(&format!("src/many/m{n}.rs"), &(0..10).map(|i| format!("pub fn f{i}(value: u32) -> u32 {{ value }}\n")).collect::<String>());
    }
    f.commit("layout");
    f.trace(&["api", "src", "-o", "tree.txt"]).ok();
    f.trace(&["api", "src", "--revision", "HEAD", "-o", "head.txt"]).ok();
    let tree = std::fs::read_to_string(f.root.join("tree.txt")).unwrap();
    assert_eq!(std::fs::read_to_string(f.root.join("head.txt")).unwrap(), tree);
    assert!(tree.contains("src/cloud.rs") && tree.contains("src/cloud/drive.rs"), "{tree}");
    assert_eq!(tree.matches("pub fn up()").count(), 1, "a link lists nothing the file it names doesn't: {tree}");
    let cut = f.trace(&["api", "src", "--revision", "HEAD"]);
    cut.ok();
    assert!(cut.stdout.lines().any(|line| line.contains("→ trace api") && line.contains("--revision HEAD")), "a collapsed file keeps its revision");
}

/// Every depth is listed unless `--max-depth` limits it, the way ripgrep
/// counts it: 1 is the files directly in the path.
#[test]
fn api_lists_every_depth_unless_max_depth_limits_it() {
    let f = Fixture::new();
    f.write("app/top.ts", "export function top(): void {}\n");
    f.write("app/a/b/c/d/deep.ts", "export function deep(): void {}\n");
    f.commit("depth");
    let files = |args: &[&str]| -> Vec<String> {
        let v = f.trace(&[&["api", "app", "--json"][..], args].concat()).json();
        v["results"].as_array().unwrap().iter().map(|row| row["file"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(files(&[]), ["app/a/b/c/d/deep.ts", "app/top.ts"]);
    assert_eq!(files(&["--max-depth", "1"]), ["app/top.ts"]);
    assert_eq!(files(&["--max-depth", "0", "app/top.ts"]), ["app/top.ts"], "a file named on the command line is always listed");
}

/// A folder named on the command line lists its files even when git
/// ignores it, itself or through a folder above it, the way ripgrep does,
/// and a file an ignore pattern matches stays out.
#[test]
fn api_read_and_structure_list_an_ignored_folder_they_are_given() {
    let f = Fixture::new();
    f.write(".gitignore", "vendor/\n*.gen.ts\n");
    f.write("gen/api.gen.ts", "export function generated(): void {}\n");
    f.write("vendor/acme/lib/client.gen.ts", "export function generated(): void {}\n");
    f.write("app.ts", "export function app(): void {}\n");
    f.commit("ignore vendor");
    f.write("vendor/acme/lib/Client.php", "<?php\nfinal class Client\n{\n    public function send(): void {}\n}\n");
    f.write("vendor/acme/nested/.git/HEAD", "ref: refs/heads/main\n");
    f.write("vendor/acme/nested/Nested.php", "<?php\nfinal class Nested {}\n");
    let api = f.trace(&["api", "vendor/acme"]);
    api.ok();
    assert!(api.stdout.contains("public function send(): void { … }"), "{}", api.stdout);
    assert!(!api.stdout.contains("generated"), "an ignored file under a named folder stays out: {}", api.stdout);
    assert!(!api.stdout.contains("Nested"), "a nested repository is its own scope: {}", api.stdout);
    let generated = f.trace(&["api", "gen"]);
    generated.ok();
    assert!(!generated.stdout.contains("generated"), "{}", generated.stdout);
    let structure = f.trace(&["structure", "vendor/acme/lib"]);
    structure.ok();
    assert!(structure.stdout.contains("file: vendor/acme/lib/Client.php"), "{}", structure.stdout);
    let read = f.trace(&["read", "vendor/acme"]);
    read.ok();
    assert!(read.stdout.contains("# vendor/acme/lib/Client.php"), "{}", read.stdout);
    let root = f.trace(&["api", ".", "--json"]).json();
    assert!(root["results"].as_array().unwrap().iter().all(|row| !row["file"].as_str().unwrap().contains("vendor")), "an ignored folder under a named one stays out: {root}");
}

/// Each row of `trace api <path> --visibility all` as its header and its
/// parent's header.
fn api_tree(f: &Fixture, path: &str) -> Vec<(String, Option<String>)> {
    let v = f.trace(&["api", path, "--visibility", "all", "--json"]).json();
    let rows = v["results"].as_array().unwrap();
    let header = |row: &serde_json::Value| row["header"].as_str().unwrap().to_string();
    rows.iter().map(|row| (header(row), row["parent"].as_u64().map(|at| header(&rows[at as usize])))).collect()
}

/// Every declaration comes from the syntax tree: each name a statement
/// declares has a row and a header of its own, a member nests under the
/// declaration whose body holds it even when the name follows the body, a
/// function body declares nothing, and one-line forms read like multi-line
/// ones.
#[test]
fn api_reads_each_declaration_from_the_syntax_tree() {
    let f = Fixture::new();
    f.write(
        "shapes.c",
        concat!(
            "typedef struct {\n    int width;\n    int (*draw)(int, char *);\n} Canvas;\n",
            "typedef int (*callback)(int);\n",
            "struct Tree { struct Tree *left, *right; unsigned flag : 1; };\n",
            "static struct { int retries; } config;\n",
            "int counter = 0;\n",
            "static const char *names[] = { \"a\", \"b\" };\n",
            "int run(int n) {\n    int total = n;\n    return total;\n}\n",
        ),
    );
    f.write("vars.go", "package vars\n\nvar Width, Height int\n\nconst A, B = 1, 2\n\ntype Point struct{ X, Y int }\n\nfunc run() {\n\tvar inner int\n\t_ = inner\n}\n");
    f.write("Box.java", "public class Box {\n    public static final int MAX = 3, MIN = 0;\n}\n");
    f.write("Flag.php", "<?php\nenum Flag { case On; case Off; }\n");
    f.write("shape.rb", "class Shape\n  def area\n    total = width * height\n    total\n  end\n\n  def size = @data.size\nend\n");
    f.commit("shapes");
    let canvas = Some("typedef struct { … } Canvas;");
    let tree = Some("struct Tree { … }");
    let expected: &[(&str, &[(&str, Option<&str>)])] = &[
        (
            "shapes.c",
            &[
                ("typedef struct { … } Canvas;", None),
                ("int width;", canvas),
                ("int (*draw)(int, char *);", canvas),
                ("typedef int (*callback)(int);", None),
                ("struct Tree { … }", None),
                ("struct Tree *left;", tree),
                ("struct Tree *right;", tree),
                ("unsigned flag : 1;", tree),
                ("static struct { … } config;", None),
                ("int retries;", Some("static struct { … } config;")),
                ("int counter = 0;", None),
                ("static const char *names[] = { … };", None),
                ("int run(int n) { … }", None),
            ],
        ),
        (
            "vars.go",
            &[
                ("package vars", None),
                ("var Width int", None),
                ("var Height int", None),
                ("const A = 1", None),
                ("const B = 2", None),
                ("type Point struct { … }", None),
                ("X int", Some("type Point struct { … }")),
                ("Y int", Some("type Point struct { … }")),
                ("func run() { … }", None),
            ],
        ),
        (
            "Box.java",
            &[
                ("public class Box { … }", None),
                ("public static final int MAX = 3;", Some("public class Box { … }")),
                ("public static final int MIN = 0;", Some("public class Box { … }")),
            ],
        ),
        ("Flag.php", &[("enum Flag { … }", None), ("case On;", Some("enum Flag { … }")), ("case Off;", Some("enum Flag { … }"))]),
        ("shape.rb", &[("class Shape { … }", None), ("def area { … }", Some("class Shape { … }")), ("def size = …", Some("class Shape { … }"))]),
    ];
    for (file, rows) in expected {
        let rows: Vec<(String, Option<String>)> = rows.iter().map(|(header, parent)| (header.to_string(), parent.map(str::to_string))).collect();
        assert_eq!(api_tree(&f, file), rows, "{file}");
    }
}

/// Visibility comes from each language's syntax, never from text that only
/// looks like it: a `private` inside a Ruby heredoc, a Rust `for<'a>` bound
/// on an inherent impl, and `require(` in a script's comment change nothing.
#[test]
fn api_visibility_ignores_text_that_only_looks_like_syntax() {
    let f = Fixture::new();
    f.write("shape.rb", "class Shape\n  def doc\n    <<~TEXT\n      private\n    TEXT\n  end\n\n  def visible\n  end\nend\n");
    f.write("parser.rs", "pub struct Parser<F> { run: F }\n\nimpl<F> Parser<F>\nwhere\n    F: for<'a> Fn(&'a str),\n{\n    fn helper(&self) {}\n}\n\npub enum Event { Moved { x: u32 } }\n");
    f.write("script.js", "// This script never calls require( or sets module.exports.\nfunction visible() {}\n");
    f.commit("lookalikes");
    let public = api_names(&f, "public");
    assert_eq!(public["shape.rb"], ["Shape", "doc", "visible"]);
    assert_eq!(public["parser.rs"], ["Event", "Moved", "Parser", "Parser<F>", "x"], "an inherent impl's private fn stays private, and a variant's fields are as public as its enum");
    assert_eq!(public["script.js"], ["visible"], "a script's top level is global");
}

/// An import or re-export prints once per statement, whole, however many
/// names it binds and lines it spans.
#[test]
fn api_prints_each_import_statement_once_and_whole() {
    let f = Fixture::new();
    f.write("index.ts", "export {\n  first,\n  second,\n} from './parts';\nimport {\n  helper,\n} from './helper';\n");
    f.write("lib.rs", "pub use crate::shapes::{Circle, Square};\nuse std::{fs, io};\n");
    f.commit("imports");
    let v = f.trace(&["api", ".", "--visibility", "all", "--json"]).json();
    let rows: Vec<(String, String, String)> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["kind"].as_str().unwrap().to_string(), row["name"].as_str().unwrap().to_string(), row["header"].as_str().unwrap().to_string()))
        .collect();
    let row = |kind: &str, name: &str, header: &str| (kind.to_string(), name.to_string(), header.to_string());
    assert_eq!(
        rows,
        [
            row("reexport", "./parts", "export {\n  first,\n  second,\n} from './parts';"),
            row("import", "helper", "import {\n  helper,\n} from './helper';"),
            row("reexport", "Circle, Square", "pub use crate::shapes::{Circle, Square};"),
            row("import", "fs, io", "use std::{fs, io};"),
        ]
    );
}

#[test]
fn api_annotates_each_file_with_its_purposes_first_sentence() {
    let f = api_repo();
    let out = f.trace(&["api", "lib.rs", "shape.py"]);
    out.ok();
    assert!(out.stdout.contains("lib.rs") && out.stdout.contains("— Shapes and their areas.\n"), "{}", out.stdout);
    assert!(out.stdout.contains("— Opens shapes.\n"), "the license header never passes for the purpose: {}", out.stdout);
    assert!(out.stdout.contains("L2    pub struct Shape { … }"), "{}", out.stdout);
}

/// Past the budget a header is never cut to its name: the least-imported
/// files collapse first, each to a line naming the command that lists it.
#[test]
fn api_collapses_the_least_imported_files_first_and_keeps_headers_whole() {
    let f = Fixture::new();
    let exports = |prefix: &str, count: usize| (0..count).map(|n| format!("export function {prefix}{n}(value: string, count: number): string {{ return value; }}\n")).collect::<String>();
    // Collapsing leaf.ts alone leaves the answer over the budget, so a second
    // file collapses too, and it must be mid.ts, never core.ts.
    f.write("core.ts", &exports("core", 200));
    f.write("mid.ts", &format!("import {{ core0 }} from './core';\n{}", exports("mid", 200)));
    f.write("leaf.ts", &format!("import {{ core0 }} from './core';\nimport {{ mid0 }} from './mid';\n{}", exports("leaf", 10)));
    f.commit("chain");
    let out = f.trace(&["api", "."]);
    out.ok();
    let collapsed = |file: &str| out.stdout.lines().any(|line| line.contains(&format!(" {file}  … ")) && line.contains("→ trace api"));
    for line in out.stdout.lines().filter(|line| line.trim_start().starts_with('L')) {
        assert!(line.ends_with("{ … }  // complexity 1"), "a header was cut: {line}");
    }
    let folds = out.stdout.lines().filter(|line| line.contains("→ trace api")).collect::<Vec<_>>().join("\n");
    assert!(collapsed("leaf.ts") && collapsed("mid.ts"), "the two least-imported files collapse first:\n{folds}");
    assert!(!collapsed("core.ts"), "the most-imported file keeps its declarations:\n{folds}");
}
