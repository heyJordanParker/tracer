//! `.sharp` files, read through `mago outline`: rows, complexity, call
//! sites, failures, the build that read them, and older revisions, each
//! against a stub `mago` that prints a version 1 outline, the Language
//! Server Protocol's document-symbol tree.

use serde_json::{json, Value};
use std::path::Path;
use tracer_cli_tests::Fixture;

const STORE: &str = "namespace Paging;

import Lib.Probe;

public class Store
{
    private int count = 0;

    public TItem pick<TItem : DatabaseEntity>(string key)
    {
        return key == \"\" ? null : Probe.run(key);
    }
}
";

const OLDER_STORE: &str = "namespace Paging;

public class Store
{
    public void take()
    {
    }
}
";

/// An LSP range over the 0-based lines `start` through `end`.
fn range(start: i64, end: i64) -> Value {
    json!({"start": {"line": start, "character": 4}, "end": {"line": end, "character": 5}})
}

/// A document symbol of `kind` spanning the 0-based lines `lines`, named on
/// its first line, holding `children`.
fn symbol(name: &str, kind: &str, detail: &str, lines: (i64, i64), children: Vec<Value>) -> Value {
    json!({
        "name": name, "kind": kind, "detail": detail,
        "range": range(lines.0, lines.1), "selectionRange": range(lines.0, lines.0),
        "visibility": "public", "supertypes": [], "attributes": [], "children": children
    })
}

/// `symbol` for a function that carries `complexity`.
fn function(name: &str, kind: &str, detail: &str, lines: (i64, i64), complexity: i64, children: Vec<Value>) -> Value {
    let mut function = symbol(name, kind, detail, lines, children);
    function["complexity"] = complexity.into();
    function
}

/// A version 1 outline in `namespace` of `symbols`, `imports`, and `references`.
fn document(namespace: &str, symbols: Vec<Value>, imports: Vec<Value>, references: Vec<Value>) -> Value {
    json!({
        "version": 1, "language": "sharp", "path": "Store.sharp", "namespace": namespace, "errors": [],
        "symbols": symbols, "imports": imports, "references": references
    })
}

/// A call reference on the 0-based `line`.
fn call(name: &str, line: i64, receiver_type: Option<&str>, target: Option<&str>) -> Value {
    json!({"name": name, "kind": "call", "range": range(line, line), "receiverType": receiver_type, "target": target})
}

/// The version 1 outline of `STORE`, its `pick` at `complexity`, with the
/// type parameter `TItem` as `pick`'s child.
fn outline(complexity: i64) -> Value {
    let mut count = symbol("count", "property", "private int count = 0;", (6, 6), vec![]);
    count["visibility"] = "private".into();
    let pick = function(
        "pick",
        "method",
        "public TItem pick<TItem : DatabaseEntity>(string key)",
        (8, 11),
        complexity,
        vec![symbol("TItem", "typeParameter", "TItem : DatabaseEntity", (8, 8), vec![])],
    );
    document(
        "Paging",
        vec![symbol(
            "Paging",
            "namespace",
            "namespace Paging;",
            (0, 12),
            vec![symbol("Store", "class", "public class Store", (4, 12), vec![count, pick])],
        )],
        vec![json!({"path": "Lib.Probe", "alias": null, "range": range(2, 2)})],
        vec![call("run", 10, Some("Lib.Probe"), Some("Lib.Probe.run"))],
    )
}

/// The version 1 outline of `OLDER_STORE`.
fn older_outline() -> Value {
    document(
        "Paging",
        vec![symbol(
            "Store",
            "class",
            "public class Store",
            (2, 7),
            vec![function("take", "method", "public void take()", (4, 6), 1, vec![])],
        )],
        vec![],
        vec![],
    )
}

/// Writes `body` as an executable shell script at `path`.
fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(path, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
}

/// A `mago` that refuses any call but `mago outline --help`, `mago outline
/// --json --stdin-input Store.sharp`, and `mago outline --json Store.sharp`,
/// then prints `newer` for `STORE`, on its stdin or on disk, and `older` for
/// any other content.
fn mago(path: &Path, newer: &Value, older: &Value) {
    script(
        path,
        &format!(
            "emit() {{\n  case \"$1\" in\n  *pick*) cat <<'JSON'\n{newer}\nJSON\n  ;;\n  *) cat <<'JSON'\n{older}\nJSON\n  ;;\n  esac\n}}\n\
             case \"$*\" in\n  'outline --help') exit 0 ;;\n  'outline --json --stdin-input Store.sharp') emit \"$(cat)\" ;;\n  'outline --json Store.sharp') emit \"$(cat Store.sharp)\" ;;\n  \
             *) echo \"called as: $*\" >&2; exit 64 ;;\nesac\n"
        ),
    );
}

/// A `mago` that refuses any call but `mago outline --help`, `mago outline
/// --json --stdin-input <file>`, and `mago outline --json <file>...`, then
/// prints the outline `outlines` pairs with each file, labelled with its path.
fn mago_for(path: &Path, outlines: &[(&str, Value)]) {
    let cases: String = outlines
        .iter()
        .map(|(file, outline)| {
            let mut outline = outline.clone();
            outline["path"] = (*file).into();
            format!("  {file}) cat <<'JSON'\n{outline}\nJSON\n  ;;\n")
        })
        .collect();
    script(
        path,
        &format!(
            "emit() {{\n  case \"$1\" in\n{cases}  *) echo \"no outline for $1\" >&2; exit 64 ;;\n  esac\n}}\n\
             [ \"$*\" = 'outline --help' ] && exit 0\n\
             [ \"$1 $2\" = 'outline --json' ] || {{ echo \"called as: $*\" >&2; exit 64; }}\n\
             if [ \"$3\" = --stdin-input ]; then\n  [ $# -eq 4 ] || {{ echo \"called as: $*\" >&2; exit 64; }}\n  cat >/dev/null\n  emit \"$4\"\n  exit\nfi\n\
             shift 2\nfor file in \"$@\"; do\n  emit \"$file\"\ndone\n"
        ),
    );
}

/// The inherited `PATH` with `directory` first.
fn path_with(directory: &Path) -> String {
    format!("{}:{}", directory.display(), std::env::var("PATH").unwrap_or_default())
}

fn path_without_mago() -> String {
    let inherited = std::env::var("PATH").unwrap_or_default();
    std::env::join_paths(std::env::split_paths(&inherited).filter(|directory| !directory.join("mago").exists()))
        .unwrap()
        .into_string()
        .unwrap()
}

/// A repository holding `STORE`, with a `mago` that prints its outline at
/// `complexity` 2 in the fixture's scratch folder, and the `PATH` that finds
/// it.
fn store() -> (Fixture, String) {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let bin = f.tmp.join("bin");
    mago(&bin.join("mago"), &outline(2), &older_outline());
    let path = path_with(&bin);
    (f, path)
}

/// The `context.files[file].surface` rows of `trace read file --json`.
fn surface(f: &Fixture, path: &str, file: &str) -> Vec<Value> {
    let json = f.trace_env(&["read", file, "--json"], &[("PATH", path)]);
    json.ok();
    json.json()["context"]["files"][file]["surface"].as_array().expect("surface rows").clone()
}

#[test]
fn a_sharp_file_reads_its_rows_and_complexity_from_mago_outline() {
    let (f, path) = store();
    let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    read.ok();
    assert!(read.stdout.contains("cyclomatic_complexity: 2"), "the front matter carries the outline's complexity: {}", read.stdout);
    assert!(read.stdout.contains("L5    Store\n"), "the class has its row: {}", read.stdout);
    assert!(read.stdout.contains("L9      pick()  // complexity 2\n"), "the method's row carries its complexity: {}", read.stdout);
    assert!(read.stdout.contains("L11:         return key"), "the lines still print: {}", read.stdout);
    assert!(!read.stdout.contains("L1    Paging"), "a namespace gives no row: {}", read.stdout);

    let surface = surface(&f, &path, "Store.sharp");
    let row = |name: &str| surface.iter().find(|row| row["name"] == name).unwrap_or_else(|| panic!("no {name} row: {surface:?}"));
    assert_eq!(row("Store")["kind"], "class", "{surface:?}");
    assert_eq!(row("Store")["parent"], Value::Null, "what a namespace holds is top-level: {surface:?}");
    assert_eq!(row("pick")["kind"], "function", "a method reads as a PHP method does: {surface:?}");
    assert_eq!(row("pick")["container"], "Store", "{surface:?}");
    assert_eq!(row("pick")["header"], "public TItem pick<TItem : DatabaseEntity>(string key)", "the header is the symbol's detail: {surface:?}");
    assert_eq!(row("pick")["cyclomatic_complexity"], 2, "{surface:?}");
    assert_eq!(row("count")["kind"], "property", "{surface:?}");
    assert!(surface.iter().all(|row| row["name"] != "Paging"), "a namespace gives no row: {surface:?}");
}

#[test]
fn a_symbol_tree_gives_rows_only_for_declarations_each_under_its_nearest_row() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let mut tree = outline(2);
    let members = tree["symbols"][0]["children"][0]["children"].as_array_mut().unwrap();
    members.retain(|member| member["name"] != "count");
    let bin = f.tmp.join("bin");
    mago(&bin.join("mago"), &tree, &older_outline());
    let surface = surface(&f, &path_with(&bin), "Store.sharp");
    let names: Vec<&Value> = surface.iter().map(|row| &row["name"]).collect();
    assert_eq!(names, ["Store", "pick"], "a namespace and a type parameter give no row: {surface:?}");
    assert_eq!(surface[0]["parent"], Value::Null, "{surface:?}");
    assert_eq!(surface[1]["parent"], 0, "the method nests under the class, past the namespace: {surface:?}");
    assert_eq!(surface[1]["header_line"], 9, "{surface:?}");
    assert_eq!(surface[1]["line"], 9, "{surface:?}");
    assert_eq!(surface[1]["end_line"], 12, "{surface:?}");
}

#[test]
fn defines_and_structure_answer_a_sharp_file_from_its_outline() {
    let (f, path) = store();
    let defines = f.trace_env(&["defines", "pick"], &[("PATH", &path)]);
    defines.ok();
    assert!(defines.stdout.contains("Store.sharp"), "defines names the file: {}", defines.stdout);
    assert!(defines.stdout.contains("pick"), "defines names the method: {}", defines.stdout);

    let structure = f.trace_env(&["structure", "Store.sharp"], &[("PATH", &path)]);
    structure.ok();
    assert!(structure.stdout.contains("public class Store"), "structure lists the class: {}", structure.stdout);
    assert!(structure.stdout.contains("pick"), "structure lists the method: {}", structure.stdout);
}

const PROBE: &str = "namespace Lib;

public class Probe
{
    public void run()
    {
    }
}
";

const OTHER: &str = "namespace Lib;

public class Other
{
    public void run()
    {
    }
}
";

const HELPERS: &str = "namespace Lib;

public void helper()
{
}
";

const CALLER: &str = "namespace Lib;

public class Caller
{
    public void go(Probe probe, mixed value)
    {
        probe.run();
        helper();
        value.run();
    }
}
";

/// The outline of a file that declares class `class` with one `run` method.
fn runner(class: &str) -> Value {
    document(
        "Lib",
        vec![symbol(
            class,
            "class",
            &format!("public class {class}"),
            (2, 7),
            vec![function("run", "method", "public void run()", (4, 6), 1, vec![])],
        )],
        vec![],
        vec![],
    )
}

/// The `[file, calling declaration, line, confidence]` rows of
/// `trace callers <query>`, over every declaration it names.
fn callers(f: &Fixture, path: &str, query: &str) -> Vec<(String, String, i64, String)> {
    let run = f.trace_env(&["callers", query, "--json"], &[("PATH", path)]);
    run.ok();
    let document = run.json();
    document["results"]
        .as_array()
        .unwrap_or_else(|| panic!("results: {document}"))
        .iter()
        .flat_map(|declaration| declaration["callers"].as_array().cloned().unwrap_or_default())
        .map(|caller| {
            (
                caller["source_file"].as_str().unwrap_or_default().to_string(),
                caller["declaration"]["name"].as_str().unwrap_or_default().to_string(),
                caller["source_line"].as_i64().unwrap_or_default(),
                caller["confidence"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_sharp_call_with_a_target_reaches_that_declaration_and_a_call_without_one_keeps_the_name_rule() {
    let f = Fixture::new();
    f.write("Lib/Probe.sharp", PROBE);
    f.write("Lib/Other.sharp", OTHER);
    f.write("Lib/helpers.sharp", HELPERS);
    f.write("Lib/Caller.sharp", CALLER);
    f.commit("calls");
    let caller = document(
        "Lib",
        vec![symbol(
            "Caller",
            "class",
            "public class Caller",
            (2, 10),
            vec![function("go", "method", "public void go(Probe probe, mixed value)", (4, 9), 1, vec![])],
        )],
        vec![],
        vec![
            call("run", 6, Some("Lib.Probe"), Some("Lib.Probe.run")),
            call("helper", 7, None, Some("Lib.helper")),
            call("run", 8, None, None),
        ],
    );
    let helpers = document("Lib", vec![function("helper", "function", "public void helper()", (2, 4), 1, vec![])], vec![], vec![]);
    let bin = f.tmp.join("bin");
    mago_for(
        &bin.join("mago"),
        &[
            ("Lib/Probe.sharp", runner("Probe")),
            ("Lib/Other.sharp", runner("Other")),
            ("Lib/helpers.sharp", helpers),
            ("Lib/Caller.sharp", caller),
        ],
    );
    let path = path_with(&bin);
    let go = |line: i64, confidence: &str| ("Lib/Caller.sharp".to_string(), "go".to_string(), line, confidence.to_string());

    assert_eq!(callers(&f, &path, "helper"), [go(8, "EXTRACTED")], "a function target reaches that function");
    assert_eq!(
        callers(&f, &path, "Probe::run"),
        [go(7, "EXTRACTED"), go(9, "AMBIGUOUS")],
        "a method target reaches that method, and a call with no target on a value reaches every method of its name"
    );
    assert_eq!(
        callers(&f, &path, "Other::run"),
        [go(9, "AMBIGUOUS")],
        "a method target reaches no other type's method"
    );
}

#[test]
fn a_call_whose_target_is_a_method_reaches_only_that_class_even_without_a_receiver_type() {
    let f = Fixture::new();
    f.write("Lib/Probe.sharp", PROBE);
    f.write("Lib/Other.sharp", OTHER);
    f.write("Lib/helpers.sharp", HELPERS);
    f.write("Lib/Caller.sharp", CALLER);
    f.commit("calls");
    let targeting = |name: &str, line: i64, target: &str, kind: &str| {
        let mut reference = call(name, line, None, Some(target));
        reference["targetKind"] = kind.into();
        reference
    };
    let caller = document(
        "Lib",
        vec![symbol(
            "Caller",
            "class",
            "public class Caller",
            (2, 10),
            vec![function("go", "method", "public void go(Probe probe, mixed value)", (4, 9), 1, vec![])],
        )],
        vec![],
        vec![
            targeting("run", 6, "Lib.Probe.run", "method"),
            targeting("run", 7, "Sharp.MapMembers.run", "method"),
            targeting("helper", 8, "Lib.helper", "function"),
        ],
    );
    let helpers = document("Lib", vec![function("helper", "function", "public void helper()", (2, 4), 1, vec![])], vec![], vec![]);
    let bin = f.tmp.join("bin");
    mago_for(
        &bin.join("mago"),
        &[
            ("Lib/Probe.sharp", runner("Probe")),
            ("Lib/Other.sharp", runner("Other")),
            ("Lib/helpers.sharp", helpers),
            ("Lib/Caller.sharp", caller),
        ],
    );
    let path = path_with(&bin);
    let go = |line: i64, confidence: &str| ("Lib/Caller.sharp".to_string(), "go".to_string(), line, confidence.to_string());

    assert_eq!(
        callers(&f, &path, "Probe::run"),
        [go(7, "EXTRACTED")],
        "a method target reaches its class's method, and a built-in's method reaches no class of the repository"
    );
    assert_eq!(callers(&f, &path, "Other::run"), [], "a method target reaches no other class's method");
    assert_eq!(callers(&f, &path, "helper"), [go(9, "EXTRACTED")], "a function target reaches that function");
}

#[test]
fn a_failing_mago_is_named_while_the_lines_still_print() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let bin = f.tmp.join("bin");
    let path = path_with(&bin);
    let cases = [
        ("cat >/dev/null\necho 'mago: boom' >&2\nexit 3\n".to_string(), "mago outline failed on Store.sharp: mago: boom"),
        (
            format!("cat >/dev/null\ncat <<'JSON'\n{}\nJSON\n", json!({"version": 2, "symbols": []})),
            "mago outline failed on Store.sharp: outline version 2",
        ),
    ];
    for (body, named) in cases {
        script(&bin.join("mago"), &body);
        for call in ["first call", "stored call"] {
            let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
            assert_eq!(read.code, 2, "{call} exits 2 for the failure: {}", read.combined());
            assert!(read.stderr.contains(named), "{call} names `{named}`: {}", read.combined());
            assert!(read.stdout.contains("L 5: public class Store"), "{call} still prints the lines: {}", read.combined());
        }
    }
}

#[test]
fn a_symbol_kind_outside_the_outlines_list_reads_as_a_row_of_unknown_kind() {
    for kind in ["trait", "variable"] {
        let f = Fixture::new();
        f.write("Store.sharp", STORE);
        f.commit("store");
        let mut tree = outline(2);
        tree["symbols"][0]["children"][0]["kind"] = kind.into();
        let bin = f.tmp.join("bin");
        mago(&bin.join("mago"), &tree, &older_outline());
        let path = path_with(&bin);
        let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
        assert_eq!(read.code, 0, "{kind}: {}", read.combined());
        assert!(!read.stderr.contains("mago outline failed"), "{kind}: the file does not fail: {}", read.combined());
        assert!(read.stdout.contains("L5    Store\n"), "{kind}: the symbol of an unknown kind has its row: {}", read.stdout);
        assert!(read.stdout.contains("L9      pick()  // complexity 2\n"), "{kind}: its children keep their rows: {}", read.stdout);

        let surface = surface(&f, &path, "Store.sharp");
        let names: Vec<&Value> = surface.iter().map(|row| &row["name"]).collect();
        assert_eq!(names, ["Store", "count", "pick"], "{kind}: every row of the outline answers: {surface:?}");
        assert_eq!(surface[0]["kind"], "unknown", "{kind}: {surface:?}");
        assert_eq!(surface[1]["parent"], 0, "{kind}: a child nests under the symbol of an unknown kind: {surface:?}");
        assert_eq!(surface[2]["parent"], 0, "{kind}: {surface:?}");
    }
}

/// A `mago` from before `outline`, as PHP# 0.7.4's: every `outline` call
/// fails the way clap refuses an unknown command, and each call is written
/// to `log`.
fn mago_without_outline(path: &Path, log: &Path) {
    script(
        path,
        &format!(
            "echo \"$*\" >> '{}'\ncat >/dev/null\necho \"error: unrecognized subcommand 'outline'\" >&2\necho >&2\necho 'Usage: mago [OPTIONS] <COMMAND>' >&2\nexit 2\n",
            log.display()
        ),
    );
}

#[test]
fn a_mago_without_outline_leaves_sharp_files_unsupported_and_every_other_fact_intact() {
    let f = Fixture::new();
    f.write("composer.json", r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#);
    f.write("app/Foo.php", "<?php\nnamespace App;\n\nclass Foo\n{\n    public function run(): void\n    {\n    }\n}\n");
    f.write(
        "app/Bar.php",
        "<?php\nnamespace App;\n\nuse App\\Foo;\n\nclass Bar\n{\n    public function go(Foo $foo): void\n    {\n        $foo->run();\n    }\n}\n",
    );
    f.write("Store.sharp", STORE);
    f.commit("app");
    let bin = f.tmp.join("bin");
    let log = f.tmp.join("mago.log");
    mago_without_outline(&bin.join("mago"), &log);
    let path = path_with(&bin);
    let quiet = |run: &tracer_cli_tests::Run, call: &str| {
        assert_eq!(run.code, 0, "{call} exits 0: {}", run.combined());
        assert!(!run.stderr.contains("mago"), "{call} names no mago failure: {}", run.combined());
    };

    let read = f.trace_env(&["read", "app/Foo.php", "--json"], &[("PATH", &path)]);
    quiet(&read, "read of a PHP file");
    assert_eq!(read.json()["context"]["files"]["app/Foo.php"]["imported_by"], 1, "the PHP file's importer still counts: {}", read.stdout);

    let sharp = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    quiet(&sharp, "read of a .sharp file");
    assert!(sharp.stdout.contains("L 5: public class Store"), "the lines still print: {}", sharp.stdout);
    assert!(!sharp.stdout.contains("pick()"), "an unsupported file has no rows: {}", sharp.stdout);

    let find = f.trace_env(&["find", "*.sharp", "."], &[("PATH", &path)]);
    quiet(&find, "find");
    assert!(find.stdout.contains("Store.sharp"), "{}", find.stdout);

    f.write("Store.sharp", &STORE.replace("count = 0", "count = 1"));
    f.write("app/Foo.php", "<?php\nnamespace App;\n\nclass Foo\n{\n    public function run(): void\n    {\n        echo 1;\n    }\n}\n");
    let diff = f.trace_env(&["diff", "--json"], &[("PATH", &path)]);
    quiet(&diff, "diff");
    assert_eq!(diff.json()["context"]["files"]["app/Foo.php"]["imported_by"], 1, "diff keeps the importer: {}", diff.stdout);

    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "outline --help\n",
        "the mago build is asked about outline once and spawned for no file"
    );

    let doctor = f.trace_env(&["doctor"], &[("PATH", &path)]);
    doctor.ok();
    assert!(doctor.stdout.contains("\u{2717} mago, for .sharp files: ") && doctor.stdout.contains("has no outline command"), "{}", doctor.stdout);
    assert!(doctor.stdout.contains("mago 0.8.1 or later, which has `mago outline`"), "{}", doctor.stdout);
    assert!(doctor.stdout.contains("All required binaries installed."), "{}", doctor.stdout);

    f.write("Store.sharp", STORE);
    mago(&bin.join("mago"), &outline(2), &older_outline());
    let updated = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    updated.ok();
    assert!(updated.stdout.contains("L9      pick()  // complexity 2\n"), "a mago with outline reads the file: {}", updated.stdout);
}

#[test]
fn another_mago_build_extracts_the_file_again() {
    let (f, path) = store();
    let first = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    first.ok();
    assert!(first.stdout.contains("// complexity 2"), "{}", first.stdout);

    mago(&f.tmp.join("bin").join("mago"), &outline(5), &older_outline());
    let replaced = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    replaced.ok();
    assert!(replaced.stdout.contains("// complexity 5"), "the new build reads the file again: {}", replaced.stdout);
}

#[test]
fn another_mago_build_reaches_the_relations_of_a_file_that_did_not_change() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let settled = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for written in [f.root.join("Store.sharp"), f.root.clone()] {
        std::fs::File::open(written).unwrap().set_modified(settled).unwrap();
    }
    let bin = f.tmp.join("bin");
    let path = path_with(&bin);
    script(&bin.join("mago"), "[ \"$*\" = 'outline --help' ] && exit 0\ncat >/dev/null\necho 'mago: boom' >&2\nexit 3\n");
    let failing = f.trace_env(&["defines", "pick"], &[("PATH", &path)]);
    assert!(failing.stderr.contains("mago: boom"), "{}", failing.combined());
    assert!(!failing.stdout.contains("Store.sharp"), "a failed file declares nothing: {}", failing.combined());

    mago(&bin.join("mago"), &outline(2), &older_outline());
    let fixed = f.trace_env(&["defines", "pick"], &[("PATH", &path)]);
    fixed.ok();
    assert!(fixed.stdout.contains("Store.sharp"), "the new build's declarations reach the index: {}", fixed.stdout);
}

#[test]
fn the_repositorys_vendor_mago_wins_over_the_one_on_path() {
    let f = Fixture::new();
    f.write(".gitignore", "vendor/\n");
    f.write("Store.sharp", STORE);
    f.commit("store");
    let bin = f.tmp.join("bin");
    mago(&bin.join("mago"), &outline(7), &older_outline());
    mago(&f.root.join("vendor").join("bin").join("mago"), &outline(3), &older_outline());
    let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path_with(&bin))]);
    read.ok();
    assert!(read.stdout.contains("// complexity 3"), "vendor/bin/mago read the file: {}", read.stdout);
}

#[test]
fn a_vendor_mago_that_cannot_run_here_gives_way_to_the_one_on_path() {
    let placeholder = "#!/bin/sh\necho \"mago's binary is not installed: run composer install\" >&2\nexit 1\n";
    let other_platform = "\u{7f}ELF\u{2}\u{1}\u{1}\u{0}";
    for (installed, why) in [(placeholder, "the Composer placeholder"), (other_platform, "a binary built for another platform")] {
        let f = Fixture::new();
        f.write(".gitignore", "vendor/\n");
        f.write("Store.sharp", STORE);
        f.commit("store");
        let bin = f.tmp.join("bin");
        mago(&bin.join("mago"), &outline(7), &older_outline());
        let vendor = f.root.join("vendor").join("bin").join("mago");
        std::fs::create_dir_all(vendor.parent().unwrap()).unwrap();
        std::fs::write(&vendor, installed).unwrap();
        std::fs::set_permissions(&vendor, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
        for call in ["first call", "stored call"] {
            let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path_with(&bin))]);
            assert_eq!(read.code, 0, "{why}, {call}: {}", read.combined());
            assert!(read.stdout.contains("// complexity 7"), "{why}, {call}: the mago on PATH read the file: {}", read.stdout);
        }
    }
}

#[test]
fn a_composer_install_behind_the_same_vendor_bin_mago_reads_the_file_again() {
    let path = path_without_mago();
    for before in ["no binary yet", "a mago without outline"] {
        let f = Fixture::new();
        f.write(".gitignore", "vendor/\n");
        f.write("Store.sharp", STORE);
        f.commit("store");
        let vendor = f.root.join("vendor");
        script(&vendor.join("bin").join("mago"), "exec \"${0%/*}/../heyjordanparker/mago-sharp/mago\" \"$@\"\n");
        let binary = vendor.join("heyjordanparker").join("mago-sharp").join("mago");
        f.write("vendor/composer/installed.json", r#"{"packages":[{"name":"heyjordanparker/mago-sharp","version":"0.8.0"}]}"#);
        if before == "a mago without outline" {
            mago_without_outline(&binary, &f.tmp.join("mago.log"));
        }
        let stale = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
        assert!(!stale.stdout.contains("pick()"), "{before}: no rows yet: {}", stale.combined());

        mago(&binary, &outline(7), &older_outline());
        f.write("vendor/composer/installed.json", r#"{"packages":[{"name":"heyjordanparker/mago-sharp","version":"0.8.4"}]}"#);
        let installed = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
        assert_eq!(installed.code, 0, "{before}: {}", installed.combined());
        assert!(installed.stdout.contains("// complexity 7"), "{before}: Composer's install reads the file again: {}", installed.stdout);
    }
}

#[test]
fn a_sharp_file_at_an_older_revision_shows_that_revisions_rows() {
    let f = Fixture::new();
    f.write("Store.sharp", OLDER_STORE);
    f.commit("older store");
    f.write("Store.sharp", STORE);
    f.commit("store");
    let bin = f.tmp.join("bin");
    mago(&bin.join("mago"), &outline(2), &older_outline());
    let read = f.trace_env(&["read", "--revision", "HEAD~1", "Store.sharp"], &[("PATH", &path_with(&bin))]);
    read.ok();
    assert!(read.stdout.contains("L3    Store\n"), "the older revision's class has its row: {}", read.stdout);
    assert!(read.stdout.contains("L5      take()  // complexity 1\n"), "the older revision's method has its row and its own complexity: {}", read.stdout);
    assert!(!read.stdout.contains("pick()"), "today's method is no row of the older revision: {}", read.stdout);
}

#[test]
fn a_window_of_a_sharp_file_prints_the_lines_its_outline_names() {
    let (f, path) = store();
    let method = f.trace_env(&["read", "Store.sharp", "--method", "pick"], &[("PATH", &path)]);
    method.ok();
    assert!(method.stdout.contains("public TItem pick<TItem : DatabaseEntity>(string key)"), "the method's header prints: {}", method.stdout);
    assert!(method.stdout.contains("return key == \"\""), "the method's body prints: {}", method.stdout);
    assert!(!method.stdout.contains("private int count"), "only the method's lines print: {}", method.stdout);

    for window in [vec!["--lines", "9:12"], vec!["--between", "pick", "^    }$"]] {
        let read = f.trace_env(&[&["read", "Store.sharp"], window.as_slice()].concat(), &[("PATH", &path)]);
        read.ok();
        assert!(read.stdout.contains("return key == \"\""), "{window:?} prints the lines: {}", read.stdout);
    }
}

#[test]
fn a_symbol_diff_of_a_sharp_file_names_the_function_whose_body_changed() {
    let f = Fixture::new();
    f.write("lib/helpers.sharp", HELPERS);
    f.commit("helpers");
    f.write("lib/helpers.sharp", "namespace Lib;\n\npublic void helper()\n{\n    run();\n}\n");
    let helpers = document("Lib", vec![function("helper", "function", "public void helper()", (2, 4), 1, vec![])], vec![], vec![]);
    let path = mago_path(&f, &[("lib/helpers.sharp", helpers)]);
    let diff = f.trace_env(&["read", "--revision", "HEAD", "--diff", "lib/helpers.sharp"], &[("PATH", &path)]);
    diff.ok();
    assert!(diff.stdout.contains("~ function helper (ref L3 → worktree L3)"), "the changed body is named: {}", diff.stdout);
}

#[test]
fn a_second_read_at_a_revision_starts_no_mago() {
    let f = Fixture::new();
    f.write("lib/Store.sharp", "public class Store\n");
    f.commit("store");
    f.write("lib/Store.sharp", "public class Shop\n");
    let (path, log) = logging_mago(&f);

    let first = f.trace_env(&["read", "--revision", "HEAD", "--diff", "lib/Store.sharp"], &[("PATH", &path)]);
    first.ok();
    assert!(first.stdout.contains("+ class Shop") && first.stdout.contains("- class Store"), "both sides answer: {}", first.stdout);
    let started = starts(&log);
    let committed = started.iter().filter(|start| *start == "outline --json --stdin-input lib/Store.sharp").count();
    assert_eq!(committed, 1, "the committed side is read once: {started:?}");

    f.trace_env(&["read", "--revision", "HEAD", "--diff", "lib/Store.sharp"], &[("PATH", &path)]).ok();
    assert_eq!(starts(&log), started, "a second read at the revision starts no mago");
}

#[test]
fn doctor_names_mago_and_its_install_when_none_is_found() {
    let f = Fixture::new();
    let missing = f.trace_env(&["doctor"], &[("PATH", &path_without_mago())]);
    missing.ok();
    assert!(missing.stdout.contains("\u{2717} mago, for .sharp files"), "{}", missing.stdout);
    assert!(
        missing.stdout.contains("# or composer require --dev heyjordanparker/mago-sharp"),
        "{}",
        missing.stdout
    );
    assert!(missing.stdout.contains("All required binaries installed."), "mago is optional: {}", missing.stdout);

    let bin = f.tmp.join("bin");
    mago(&bin.join("mago"), &outline(2), &older_outline());
    let found = f.trace_env(&["doctor"], &[("PATH", &path_with(&bin))]);
    found.ok();
    assert!(found.stdout.contains("\u{2713} mago, for .sharp files"), "{}", found.stdout);
}

const MAGO_NOTICE: &str = "mago: not found, so .sharp files show no declarations or complexity. Install it: curl ";

const COMPLEXITY_KEYS: [&str; 4] = ["cyclomatic_complexity", "complexity_rank", "functions", "max_function_complexity"];

#[test]
fn a_file_no_reader_reads_shows_no_complexity_functions_or_rank() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.write("notes.zzz", "if (a) { b(); }\n");
    f.commit("unread");
    let path = path_without_mago();
    for file in ["Store.sharp", "notes.zzz"] {
        for command in ["info", "read"] {
            let text = f.trace_env(&[command, file], &[("PATH", &path)]);
            text.ok();
            for key in COMPLEXITY_KEYS {
                assert!(!text.stdout.contains(&format!("{key}:")), "{command} {file} prints no {key}: {}", text.stdout);
            }
            assert!(!text.stdout.contains("Functions ("), "{command} {file} lists no functions table: {}", text.stdout);
        }
        let json = f.trace_env(&["info", file, "--json"], &[("PATH", &path)]);
        json.ok();
        let document = json.json();
        let facts = &document["context"]["files"][file];
        assert!(facts["lines"].is_u64(), "the other facts still answer: {document}");
        for key in COMPLEXITY_KEYS {
            assert!(facts.get(key).is_none(), "{file}'s JSON facts carry no {key}: {document}");
        }
        assert!(document["counts"].get("functions").is_none(), "{file}'s JSON counts carry no functions: {document}");
    }
}

#[test]
fn the_first_call_that_shows_an_unread_sharp_file_names_the_mago_install_once() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.write("Older.sharp", OLDER_STORE);
    f.commit("unread");
    let path = path_without_mago();
    for files in [vec!["Store.sharp"], vec!["Store.sharp", "Older.sharp"]] {
        let info = f.trace_env(&[&["info"], files.as_slice()].concat(), &[("PATH", &path)]);
        assert_eq!(info.code, 0, "{files:?}: a missing mago changes no exit code: {}", info.combined());
        assert_eq!(info.stdout.matches(MAGO_NOTICE).count(), 1, "{files:?}: the notice prints once: {}", info.stdout);
        assert!(
            info.stdout.trim_end().ends_with("# or composer require --dev heyjordanparker/mago-sharp"),
            "{files:?}: the text ends with the notice and its install command: {}",
            info.stdout
        );
        assert!(!info.stderr.contains("mago"), "{files:?}: nothing about mago reaches stderr: {}", info.stderr);
    }
}

#[test]
fn a_sharp_file_names_its_language_sharp_whether_or_not_mago_read_it() {
    let (f, path) = store();
    for (reader, path) in [("no mago", path_without_mago()), ("a mago with outline", path)] {
        let info = f.trace_env(&["info", "Store.sharp", "--json"], &[("PATH", &path)]);
        info.ok();
        let document = info.json();
        assert_eq!(document["context"]["files"]["Store.sharp"]["language"], "sharp", "{reader}: {document}");
    }
}

#[test]
fn installing_mago_reads_an_unread_sharp_file_at_its_outlines_complexity_and_ends_the_notice() {
    let (f, path) = store();
    let unread = f.trace_env(&["info", "Store.sharp"], &[("PATH", &path_without_mago())]);
    unread.ok();
    assert!(!unread.stdout.contains("cyclomatic_complexity:"), "{}", unread.stdout);
    assert!(unread.stdout.contains(MAGO_NOTICE), "{}", unread.stdout);

    let read = f.trace_env(&["info", "Store.sharp"], &[("PATH", &path)]);
    read.ok();
    assert!(read.stdout.contains("cyclomatic_complexity: 2\n"), "the outline's complexity prints: {}", read.stdout);
    assert!(read.stdout.contains("complexity_rank: low\n"), "{}", read.stdout);
    assert!(read.stdout.contains("functions: 1\n"), "{}", read.stdout);
    assert!(!read.stdout.contains("mago:"), "a mago with outline is not named: {}", read.stdout);
}

#[test]
fn a_working_mago_that_fails_on_one_file_names_that_failure_and_no_missing_mago() {
    let f = Fixture::new();
    f.write("Lib/Probe.sharp", PROBE);
    f.write("Store.sharp", STORE);
    f.commit("one outline");
    let path = mago_path(&f, &[("Lib/Probe.sharp", runner("Probe"))]);
    let info = f.trace_env(&["info", "Lib/Probe.sharp", "Store.sharp"], &[("PATH", &path)]);
    assert_eq!(info.code, 2, "the failure exits 2: {}", info.combined());
    assert!(info.stderr.contains("mago outline failed on Store.sharp"), "{}", info.combined());
    assert!(!info.stdout.contains("mago:"), "a found mago is never named missing: {}", info.stdout);
    assert!(info.stdout.contains("cyclomatic_complexity: 1\n"), "the file mago read keeps its complexity: {}", info.stdout);
}

#[test]
fn an_outline_visibility_outside_its_list_reads_as_unknown_and_the_file_answers() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let mut tree = outline(2);
    tree["symbols"][0]["children"][0]["children"][0]["visibility"] = "fileprivate".into();
    let bin = f.tmp.join("bin");
    mago(&bin.join("mago"), &tree, &older_outline());
    let path = path_with(&bin);
    let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    assert_eq!(read.code, 0, "{}", read.combined());
    assert!(!read.stderr.contains("mago outline failed"), "{}", read.combined());
    let names: Vec<Value> = surface(&f, &path, "Store.sharp").iter().map(|row| row["name"].clone()).collect();
    assert_eq!(names, ["Store", "count", "pick"], "every row answers, the unknown visibility's included");
}

#[test]
fn an_outline_reference_of_a_kind_outside_its_list_is_left_out_and_the_others_resolve() {
    let f = Fixture::new();
    f.write("Lib/Probe.sharp", PROBE);
    f.write("Store.sharp", STORE);
    f.commit("store");
    let mut tree = outline(2);
    let references = tree["references"].as_array_mut().unwrap();
    references.insert(0, json!({"name": "Probe", "kind": "attribute", "range": range(10, 10)}));
    let path = mago_path(&f, &[("Lib/Probe.sharp", runner("Probe")), ("Store.sharp", tree)]);
    let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path)]);
    assert_eq!(read.code, 0, "{}", read.combined());
    assert!(!read.stderr.contains("mago outline failed"), "{}", read.combined());
    assert!(read.stdout.contains("L9      pick()  // complexity 2\n"), "{}", read.stdout);
    let sites: Vec<(String, String, i64)> = callers(&f, &path, "Probe::run").into_iter().map(|(file, caller, line, _)| (file, caller, line)).collect();
    assert_eq!(sites, [("Store.sharp".to_string(), "pick".to_string(), 11)], "the call beside the unknown reference still resolves");
}

/// The `imported_by` count `trace read file --json` gives `file`.
fn imported_by(f: &Fixture, path: &str, file: &str) -> Value {
    let read = f.trace_env(&["read", file, "--json"], &[("PATH", path)]);
    read.ok();
    read.json()["context"]["files"][file]["imported_by"].clone()
}

/// A `mago_for` stub in the fixture's scratch folder for `outlines`, and the
/// `PATH` that finds it.
fn mago_path(f: &Fixture, outlines: &[(&str, Value)]) -> String {
    let bin = f.tmp.join("bin");
    mago_for(&bin.join("mago"), outlines);
    path_with(&bin)
}

const PAGING_STORE: &str = "namespace Paging;

public class Store
{
    public static Store make()
    {
        return new Store();
    }

    public void save()
    {
    }
}
";

#[test]
fn a_php_caller_reaches_a_sharp_class_through_its_use_at_extracted() {
    let f = Fixture::new();
    f.write("composer.json", r#"{"autoload": {"psr-4": {"Paging\\": "lib/Paging/", "App\\": "app/"}}}"#);
    f.write("lib/Paging/Store.sharp", PAGING_STORE);
    f.write(
        "app/Saver.php",
        "<?php\nnamespace App;\n\nuse Paging\\Store;\n\nclass Saver\n{\n    public function keep(): void\n    {\n        Store::make();\n        (new Store)->save();\n    }\n}\n",
    );
    f.commit("store");
    let store = document(
        "Paging",
        vec![symbol(
            "Paging",
            "namespace",
            "namespace Paging;",
            (0, 12),
            vec![symbol(
                "Store",
                "class",
                "public class Store",
                (2, 12),
                vec![
                    function("make", "method", "public static Store make()", (4, 7), 1, vec![]),
                    function("save", "method", "public void save()", (9, 11), 1, vec![]),
                ],
            )],
        )],
        vec![],
        vec![],
    );
    let path = mago_path(&f, &[("lib/Paging/Store.sharp", store)]);
    let keep = |line: i64| ("app/Saver.php".to_string(), "keep".to_string(), line, "EXTRACTED".to_string());

    assert_eq!(callers(&f, &path, "make"), [keep(10)], "a static call reaches the Sharp method its `use` names");
    assert_eq!(callers(&f, &path, "Store::save"), [keep(11)], "a call on `new Store` reaches the Sharp method");
    assert_eq!(imported_by(&f, &path, "lib/Paging/Store.sharp"), 1, "the PHP `use` is an edge to the .sharp file");
}

#[test]
fn a_sharp_import_reaches_a_php_file_through_psr4_and_counts_as_its_importer() {
    let f = Fixture::new();
    f.write("composer.json", r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#);
    f.write(
        "app/Billing/Invoice.php",
        "<?php\nnamespace App\\Billing;\n\nclass Invoice\n{\n    public function total(): int\n    {\n        return 0;\n    }\n}\n",
    );
    f.write(
        "app/Reports/Monthly.sharp",
        "namespace App.Reports;\n\nimport App.Billing.Invoice;\n\npublic class Monthly\n{\n    public void sum(Invoice invoice)\n    {\n        invoice.total();\n    }\n}\n",
    );
    f.commit("billing");
    let monthly = document(
        "App.Reports",
        vec![symbol(
            "Monthly",
            "class",
            "public class Monthly",
            (4, 10),
            vec![function("sum", "method", "public void sum(Invoice invoice)", (6, 9), 1, vec![])],
        )],
        vec![json!({"path": "App.Billing.Invoice", "alias": null, "range": range(2, 2)})],
        vec![call("total", 8, Some("App.Billing.Invoice"), Some("App.Billing.Invoice.total"))],
    );
    let path = mago_path(&f, &[("app/Reports/Monthly.sharp", monthly)]);

    assert_eq!(imported_by(&f, &path, "app/Billing/Invoice.php"), 1, "the Sharp importer counts");
    assert_eq!(
        callers(&f, &path, "total"),
        [("app/Reports/Monthly.sharp".to_string(), "sum".to_string(), 9, "EXTRACTED".to_string())],
        "a typed member call reaches the PHP method the import names"
    );
}

#[test]
fn a_psr4_use_reaches_only_the_php_or_sharp_file_its_class_names() {
    let f = Fixture::new();
    let foo = "<?php\nnamespace App;\n\nclass Foo\n{\n    public function run(): void\n    {\n    }\n}\n";
    f.write("composer.json", r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#);
    f.write("app/Foo.php", foo);
    f.write("app/Foo.phtml", foo);
    f.write("app/Bar.php", "<?php\nnamespace App;\n\nuse App\\Foo;\n\nclass Bar\n{\n}\n");
    f.commit("foo");
    let path = mago_path(&f, &[]);

    let info = f.trace_env(&["info", "app/Bar.php", "--json"], &[("PATH", &path)]);
    info.ok();
    let dependencies: Vec<(String, String)> = info.json()["context"]["files"]["app/Bar.php"]["dependencies"]
        .as_array()
        .unwrap_or_else(|| panic!("dependencies: {}", info.stdout))
        .iter()
        .map(|dependency| (dependency["module"].as_str().unwrap_or_default().to_string(), dependency["confidence"].as_str().unwrap_or_default().to_string()))
        .collect();
    assert_eq!(
        dependencies,
        [("app/Foo".to_string(), "EXTRACTED".to_string())],
        "`use App\\Foo;` names app/Foo.php alone, never the app/Foo.phtml ctags reads as PHP"
    );
}

#[test]
fn a_class_inherits_methods_across_php_and_sharp_in_either_direction() {
    let f = Fixture::new();
    f.write("composer.json", r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#);
    f.write(
        "app/Base.php",
        "<?php\nnamespace App;\n\nclass Base\n{\n    public function save(): void\n    {\n    }\n}\n",
    );
    f.write(
        "app/Sharp/Report.sharp",
        "namespace App.Sharp;\n\nimport App.Base;\n\npublic class Report : Base\n{\n    public void run()\n    {\n        this.save();\n    }\n}\n",
    );
    f.write(
        "app/Child.php",
        "<?php\nnamespace App;\n\nuse App\\Sharp\\Report;\n\nclass Child extends Report\n{\n    public function go(): void\n    {\n        $this->run();\n    }\n}\n",
    );
    f.commit("lineage");
    let mut report = symbol(
        "Report",
        "class",
        "public class Report : Base",
        (4, 10),
        vec![function("run", "method", "public void run()", (6, 9), 1, vec![])],
    );
    report["supertypes"] = json!(["App.Base"]);
    let outline = document(
        "App.Sharp",
        vec![report],
        vec![json!({"path": "App.Base", "alias": null, "range": range(2, 2)})],
        vec![call("save", 8, Some("App.Sharp.Report"), Some("App.Sharp.Report.save"))],
    );
    let path = mago_path(&f, &[("app/Sharp/Report.sharp", outline)]);

    assert_eq!(
        callers(&f, &path, "Base::save"),
        [("app/Sharp/Report.sharp".to_string(), "run".to_string(), 9, "EXTRACTED".to_string())],
        "a call on the Sharp type reaches the method it inherits from its PHP parent"
    );
    assert_eq!(
        callers(&f, &path, "Report::run"),
        [("app/Child.php".to_string(), "go".to_string(), 10, "EXTRACTED".to_string())],
        "a call on the PHP type reaches the method it inherits from its Sharp parent"
    );
}

#[test]
fn a_typescript_or_rust_call_never_reaches_a_sharp_or_php_declaration() {
    let f = Fixture::new();
    f.write("lib/helpers.sharp", HELPERS);
    f.write("lib/Caller.sharp", "namespace Lib;\n\npublic void go()\n{\n    helper();\n}\n");
    f.write("app/run.php", "<?php\n\nfunction start(): void\n{\n    helper();\n}\n");
    f.write("web/app.ts", "export function boot(): void {\n  helper();\n}\n");
    f.write("src/lib.rs", "pub fn launch() {\n    helper();\n}\n");
    f.commit("helpers");
    let helpers = document("Lib", vec![function("helper", "function", "public void helper()", (2, 4), 1, vec![])], vec![], vec![]);
    let caller = document(
        "Lib",
        vec![function("go", "function", "public void go()", (2, 5), 1, vec![])],
        vec![],
        vec![call("helper", 4, None, Some("Lib.helper"))],
    );
    let path = mago_path(&f, &[("lib/helpers.sharp", helpers), ("lib/Caller.sharp", caller)]);

    assert_eq!(
        callers(&f, &path, "helper"),
        [
            ("lib/Caller.sharp".to_string(), "go".to_string(), 5, "EXTRACTED".to_string()),
            ("app/run.php".to_string(), "start".to_string(), 5, "INFERRED".to_string()),
        ],
        "PHP and Sharp resolve with each other, and TypeScript and Rust with neither"
    );
}

#[test]
fn a_call_through_a_subclass_receiver_reaches_the_method_its_base_class_declares_at_extracted() {
    let f = Fixture::new();
    let named = |class: &str| format!("namespace Shop;\n\npublic class {class}\n{{\n    public string name() {{ return \"{class}\"; }}\n}}\n");
    f.write("Shop/Shape.sharp", &named("Shape"));
    f.write("Shop/Label.sharp", &named("Label"));
    f.write("Shop/Square.sharp", "namespace Shop;\n\npublic class Square : Shape\n{\n}\n");
    f.write("Shop/Pen.sharp", "namespace Shop;\n\npublic class Pen\n{\n    public string draw(Square square) { return square.name(); }\n}\n");
    f.commit("shapes");
    let naming = |class: &str| {
        let class = symbol(class, "class", &format!("public class {class}"), (2, 5), vec![method("name", "public string name()", 4, None, vec![])]);
        document("Shop", vec![class], vec![], vec![])
    };
    let mut square = symbol("Square", "class", "public class Square : Shape", (2, 4), vec![]);
    square["supertypes"] = json!(["Shop.Shape"]);
    let pen = document(
        "Shop",
        vec![symbol("Pen", "class", "public class Pen", (2, 5), vec![method("draw", "public string draw(Square square)", 4, None, vec![])])],
        vec![],
        vec![call("name", 4, Some("Shop.Square"), Some("Shop.Square.name"))],
    );
    let path = mago_path(
        &f,
        &[
            ("Shop/Shape.sharp", naming("Shape")),
            ("Shop/Label.sharp", naming("Label")),
            ("Shop/Square.sharp", document("Shop", vec![square], vec![], vec![])),
            ("Shop/Pen.sharp", pen),
        ],
    );

    assert_eq!(
        callers(&f, &path, "Shape::name"),
        [("Shop/Pen.sharp".to_string(), "draw".to_string(), 5, "EXTRACTED".to_string())],
        "Shop.Square.name names the subclass, and the walk up its supertypes reaches the method Shape declares"
    );
    assert_eq!(callers(&f, &path, "Label::name"), [], "a method of the same name outside the lineage takes no call");
}

#[test]
fn a_call_through_a_trait_the_class_header_joins_reaches_the_trait_method_at_extracted() {
    let f = Fixture::new();
    f.write("app/Greets.php", "<?php\nnamespace App;\n\ntrait Greets\n{\n    public function greet(): string\n    {\n        return 'hi';\n    }\n}\n");
    f.write("app/Host.sharp", "namespace App;\n\ninternal final class Host : Greets\n{\n    internal string welcome()\n    {\n        return this.greet() + '!';\n    }\n}\n");
    f.commit("trait");
    let mut host = symbol("Host", "class", "internal final class Host : Greets", (2, 8), vec![function("welcome", "method", "internal string welcome()", (4, 7), 1, vec![])]);
    host["supertypes"] = json!(["App.Greets"]);
    let outline = document("App", vec![host], vec![], vec![call("greet", 6, Some("App.Host"), Some("App.Host.greet"))]);
    let path = mago_path(&f, &[("app/Host.sharp", outline)]);

    assert_eq!(
        callers(&f, &path, "Greets::greet"),
        [("app/Host.sharp".to_string(), "welcome".to_string(), 7, "EXTRACTED".to_string())],
        "the PHP trait in Host's header declares greet, so App.Host.greet reaches it"
    );
}

#[test]
fn a_trait_method_wins_over_the_base_class_method_of_the_same_name() {
    let f = Fixture::new();
    f.write("app/Base.sharp", "namespace App;\n\npublic class Base\n{\n    public string name() { return \"base\"; }\n}\n");
    f.write("app/Names.php", "<?php\nnamespace App;\n\ntrait Names\n{\n    public function name(): string\n    {\n        return 'trait';\n    }\n}\n");
    f.write("app/Host.sharp", "namespace App;\n\npublic class Host : Base, Names\n{\n    public string greet() { return this.name(); }\n}\n");
    f.commit("trait over base");
    let base = symbol("Base", "class", "public class Base", (2, 5), vec![method("name", "public string name()", 4, None, vec![])]);
    let mut host = symbol("Host", "class", "public class Host : Base, Names", (2, 5), vec![method("greet", "public string greet()", 4, None, vec![])]);
    host["supertypes"] = json!(["App.Base", "App.Names"]);
    let path = mago_path(
        &f,
        &[
            ("app/Base.sharp", document("App", vec![base], vec![], vec![])),
            ("app/Host.sharp", document("App", vec![host], vec![], vec![call("name", 4, Some("App.Host"), Some("App.Host.name"))])),
        ],
    );

    assert_eq!(
        callers(&f, &path, "Names::name"),
        [("app/Host.sharp".to_string(), "greet".to_string(), 5, "EXTRACTED".to_string())],
        "PHP looks a method up in the class's traits before its base class, whatever order the header names them"
    );
    assert_eq!(callers(&f, &path, "Base::name"), [], "the base class's name is not the one the call runs");
}

#[test]
fn a_super_call_reaches_the_base_class_method_at_extracted() {
    let f = Fixture::new();
    f.write("Shop/Shape.sharp", "namespace Shop;\n\npublic class Shape\n{\n    public string name() { return \"shape\"; }\n}\n");
    f.write("Shop/Circle.sharp", "namespace Shop;\n\npublic class Circle : Shape\n{\n    public string name() { return super.name() + \"!\"; }\n}\n");
    f.commit("shapes");
    let shape = symbol("Shape", "class", "public class Shape", (2, 5), vec![method("name", "public string name()", 4, None, vec![])]);
    let mut circle = symbol("Circle", "class", "public class Circle : Shape", (2, 5), vec![method("name", "public string name()", 4, None, vec![])]);
    circle["supertypes"] = json!(["Shop.Shape"]);
    let path = mago_path(
        &f,
        &[
            ("Shop/Shape.sharp", document("Shop", vec![shape], vec![], vec![])),
            ("Shop/Circle.sharp", document("Shop", vec![circle], vec![], vec![call("name", 4, Some("Shop.Shape"), Some("Shop.Shape.name"))])),
        ],
    );

    assert_eq!(
        callers(&f, &path, "Shape::name"),
        [("Shop/Circle.sharp".to_string(), "name".to_string(), 5, "EXTRACTED".to_string())],
        "super.name() targets the base class's name"
    );
    assert_eq!(callers(&f, &path, "Circle::name"), [], "the override that holds the call is not its target");
}

#[test]
fn a_super_call_naming_a_supertype_reaches_that_supertypes_method_at_extracted() {
    let f = Fixture::new();
    f.write("Shop/Base.sharp", "namespace Shop;\n\npublic class Base\n{\n    public string label() { return \"base\"; }\n}\n");
    f.write("Shop/HasLabel.sharp", "namespace Shop;\n\npublic interface HasLabel\n{\n    public string label() { return \"label\"; }\n}\n");
    f.write("Shop/Tag.sharp", "namespace Shop;\n\npublic class Tag : Base, HasLabel\n{\n    public string label() { return super<HasLabel>.label(); }\n}\n");
    f.commit("labels");
    let labelled = |kind: &str, name: &str| symbol(name, kind, &format!("public {kind} {name}"), (2, 5), vec![method("label", "public string label()", 4, None, vec![])]);
    let mut tag = symbol("Tag", "class", "public class Tag : Base, HasLabel", (2, 5), vec![method("label", "public string label()", 4, None, vec![])]);
    tag["supertypes"] = json!(["Shop.Base", "Shop.HasLabel"]);
    let path = mago_path(
        &f,
        &[
            ("Shop/Base.sharp", document("Shop", vec![labelled("class", "Base")], vec![], vec![])),
            ("Shop/HasLabel.sharp", document("Shop", vec![labelled("interface", "HasLabel")], vec![], vec![])),
            ("Shop/Tag.sharp", document("Shop", vec![tag], vec![], vec![call("label", 4, Some("Shop.HasLabel"), Some("Shop.HasLabel.label"))])),
        ],
    );

    assert_eq!(
        callers(&f, &path, "HasLabel::label"),
        [("Shop/Tag.sharp".to_string(), "label".to_string(), 5, "EXTRACTED".to_string())],
        "super<HasLabel>.label() targets HasLabel's label"
    );
    assert_eq!(callers(&f, &path, "Base::label"), [], "the base class Tag names first takes no call");
}

#[test]
fn a_call_whose_target_is_outside_the_repository_gives_no_caller_row() {
    let f = Fixture::new();
    f.write("lib/sorting.sharp", "namespace Lib;\n\npublic void ksort(Map rows)\n{\n}\n");
    f.write("lib/Table.sharp", "namespace Lib;\n\npublic class Table\n{\n    public void sort(Map rows)\n    {\n        global.ksort(rows);\n    }\n}\n");
    f.commit("sorting");
    let sorting = document("Lib", vec![function("ksort", "function", "public void ksort(Map rows)", (2, 4), 1, vec![])], vec![], vec![]);
    let table = document(
        "Lib",
        vec![symbol("Table", "class", "public class Table", (2, 8), vec![function("sort", "method", "public void sort(Map rows)", (4, 7), 1, vec![])])],
        vec![],
        vec![call("ksort", 6, None, Some("ksort"))],
    );
    let path = mago_path(&f, &[("lib/sorting.sharp", sorting), ("lib/Table.sharp", table)]);

    assert_eq!(callers(&f, &path, "ksort"), [], "global.ksort() targets PHP's ksort, never Lib's");
}

#[test]
fn constructing_a_case_that_carries_data_is_a_caller_of_that_case() {
    let f = Fixture::new();
    f.write(
        "App/Parcels/ParcelState.sharp",
        "namespace App.Parcels;\n\npublic machine ParcelState\n{\n    case Awaiting(Receipt receipt);\n\n    case Pending;\n\n    public static ParcelState.Awaiting opened(Receipt receipt) => ParcelState.Awaiting(receipt);\n}\n",
    );
    f.write("App/Parcels/Desk.sharp", "namespace App.Parcels;\n\npublic class Desk\n{\n    public ParcelState open(Receipt receipt) => ParcelState.Awaiting(receipt);\n}\n");
    f.commit("parcels");
    let awaiting = |line: i64| call("Awaiting", line, Some("App.Parcels.ParcelState"), Some("App.Parcels.ParcelState.Awaiting"));
    let state = symbol(
        "ParcelState",
        "enum",
        "public machine ParcelState",
        (2, 9),
        vec![
            symbol("Awaiting", "enumMember", "case Awaiting(Receipt receipt)", (4, 4), vec![]),
            symbol("Pending", "enumMember", "case Pending", (6, 6), vec![]),
            method("opened", "public static ParcelState.Awaiting opened(Receipt receipt)", 8, Some("App.Parcels.ParcelState.Awaiting"), vec![]),
        ],
    );
    let desk = symbol("Desk", "class", "public class Desk", (2, 5), vec![method("open", "public ParcelState open(Receipt receipt)", 4, None, vec![])]);
    let path = mago_path(
        &f,
        &[
            ("App/Parcels/ParcelState.sharp", document("App.Parcels", vec![state], vec![], vec![awaiting(8)])),
            ("App/Parcels/Desk.sharp", document("App.Parcels", vec![desk], vec![], vec![awaiting(4)])),
        ],
    );
    let constructs = |file: &str, caller: &str, line: i64| (file.to_string(), caller.to_string(), line, "EXTRACTED".to_string());

    assert_eq!(
        callers(&f, &path, "ParcelState::Awaiting"),
        [constructs("App/Parcels/Desk.sharp", "open", 5), constructs("App/Parcels/ParcelState.sharp", "opened", 9)],
        "ParcelState.Awaiting(receipt) constructs the case, so it is the case's caller"
    );
    let plain = f.trace_env(&["callers", "Pending"], &[("PATH", &path)]);
    plain.code_is(2);
    assert!(plain.stderr.contains("a property has readers"), "a case without data stays a property: {}", plain.combined());
}

#[test]
fn a_call_to_a_method_of_a_case_that_carries_data_reaches_that_case_alone() {
    let f = Fixture::new();
    f.write(
        "App/Seats/SeatStatus.sharp",
        "namespace App.Seats;\n\npublic machine SeatStatus\n{\n    case Held(Instant since)\n    {\n        public SeatStatus release() => this;\n    }\n    case Released(Instant at)\n    {\n        public SeatStatus release() => this;\n    }\n    law ending(SeatStatus.Held held) => held.release() == held;\n}\n",
    );
    f.commit("seats");
    let case = |name: &str, lines: (i64, i64), at: i64| {
        symbol(name, "enumMember", &format!("case {name}(Instant since)"), lines, vec![method("release", "public SeatStatus release()", at, None, vec![])])
    };
    let status = symbol(
        "SeatStatus",
        "enum",
        "public machine SeatStatus",
        (2, 13),
        vec![case("Held", (4, 7), 6), case("Released", (8, 11), 10), method("ending", "law ending(SeatStatus.Held held)", 12, None, vec![])],
    );
    let release = call("release", 12, Some("App.Seats.SeatStatus.Held"), Some("App.Seats.SeatStatus.Held.release"));
    let path = mago_path(&f, &[("App/Seats/SeatStatus.sharp", document("App.Seats", vec![status], vec![], vec![release]))]);

    assert_eq!(
        callers(&f, &path, "Held::release"),
        [("App/Seats/SeatStatus.sharp".to_string(), "ending".to_string(), 13, "EXTRACTED".to_string())],
        "held.release() reaches Held's release"
    );
    assert_eq!(callers(&f, &path, "Released::release"), [], "Released's release has no caller");
}

#[test]
fn a_call_whose_target_is_a_property_holding_a_function_is_a_caller_of_that_property() {
    let f = Fixture::new();
    f.write("Demo/Cashier.sharp", "namespace Demo;\n\npublic class Cashier\n{\n    private Function<int(int)> discount;\n\n    public int pay(int cents) => this.discount(cents);\n}\n");
    f.commit("cashier");
    let cashier = symbol(
        "Cashier",
        "class",
        "public class Cashier",
        (2, 7),
        vec![
            symbol("discount", "property", "private Function<int(int)> discount", (4, 4), vec![]),
            method("pay", "public int pay(int cents)", 6, None, vec![]),
        ],
    );
    let discount = call("discount", 6, Some("Demo.Cashier"), Some("Demo.Cashier.discount"));
    let path = mago_path(&f, &[("Demo/Cashier.sharp", document("Demo", vec![cashier], vec![], vec![discount]))]);

    assert_eq!(
        callers(&f, &path, "discount"),
        [("Demo/Cashier.sharp".to_string(), "pay".to_string(), 7, "EXTRACTED".to_string())],
        "this.discount(cents) targets the property that holds the function, so pay calls it"
    );
}

#[test]
fn a_property_no_call_target_names_answers_no_callers() {
    let f = Fixture::new();
    f.write("Shop/Shelf.sharp", "namespace Shop;\n\npublic class Shelf\n{\n    public int total = 0;\n\n    public int sum() => this.total;\n}\n");
    f.write("Shop/Till.sharp", "namespace Shop;\n\npublic class Till\n{\n    public int total() => 3;\n\n    public int ring() => this.total();\n}\n");
    f.commit("shop");
    let shelf = symbol(
        "Shelf",
        "class",
        "public class Shelf",
        (2, 7),
        vec![symbol("total", "property", "public int total = 0;", (4, 4), vec![]), method("sum", "public int sum()", 6, None, vec![])],
    );
    let till = symbol(
        "Till",
        "class",
        "public class Till",
        (2, 7),
        vec![method("total", "public int total()", 4, None, vec![]), method("ring", "public int ring()", 6, None, vec![])],
    );
    let path = mago_path(
        &f,
        &[
            ("Shop/Shelf.sharp", document("Shop", vec![shelf], vec![], vec![])),
            ("Shop/Till.sharp", document("Shop", vec![till], vec![], vec![call("total", 6, Some("Shop.Till"), Some("Shop.Till.total"))])),
        ],
    );

    let shared = f.trace_env(&["callers", "total", "--json"], &[("PATH", &path)]);
    shared.ok();
    let kinds: Vec<String> = shared.json()["results"]
        .as_array()
        .expect("results")
        .iter()
        .map(|declaration| format!("{} {}", declaration["kind"].as_str().unwrap_or_default(), declaration["source_file"].as_str().unwrap_or_default()))
        .collect();
    assert_eq!(kinds, ["function Shop/Till.sharp"], "the property no target names gives no row beside the method: {kinds:?}");
    let alone = f.trace_env(&["callers", "Shelf::total"], &[("PATH", &path)]);
    alone.code_is(2);
    assert!(
        alone.stderr.contains("a property has readers, not callers; tracer does not extract reads"),
        "a property no target names keeps the refusal: {}",
        alone.combined()
    );
}

#[test]
fn a_call_in_a_promoted_parameters_default_is_a_call_from_the_constructor() {
    let f = Fixture::new();
    f.write("Shop/Stamp.sharp", "namespace Shop;\n\npublic class Stamp\n{\n    public static int seed() => 40;\n}\n");
    f.write(
        "Shop/Ledger.sharp",
        "namespace Shop;\n\npublic class Ledger\n{\n    public Ledger(\n        public Stamp made { get; } = new Stamp(Stamp.seed()),\n    ) { }\n}\n",
    );
    f.commit("ledger");
    let stamp = symbol("Stamp", "class", "public class Stamp", (2, 5), vec![method("seed", "public static int seed()", 4, None, vec![])]);
    let ledger = symbol(
        "Ledger",
        "class",
        "public class Ledger",
        (2, 7),
        vec![
            function("Ledger", "constructor", "public Ledger(public Stamp made { get; } = new Stamp(Stamp.seed()))", (4, 6), 1, vec![]),
            symbol("made", "property", "public Stamp made", (5, 5), vec![]),
        ],
    );
    let path = mago_path(
        &f,
        &[
            ("Shop/Stamp.sharp", document("Shop", vec![stamp], vec![], vec![])),
            ("Shop/Ledger.sharp", document("Shop", vec![ledger], vec![], vec![call("seed", 5, Some("Shop.Stamp"), Some("Shop.Stamp.seed"))])),
        ],
    );

    assert_eq!(
        callers(&f, &path, "seed"),
        [("Shop/Ledger.sharp".to_string(), "Ledger".to_string(), 6, "EXTRACTED".to_string())],
        "a parameter's default belongs to the constructor's parameter list, never to the property it promotes"
    );
}

#[test]
fn a_call_in_a_super_call_after_a_promoted_property_on_its_line_is_a_call_from_the_constructor() {
    let f = Fixture::new();
    f.write(
        "Shop/InvalidFields.sharp",
        "namespace Shop;\n\npublic class InvalidFields : Problem\n{\n    public InvalidFields(public Map<string, string> fields { get; }) : super(InvalidFields.describe(fields)) { }\n\n    private static string describe(Map<string, string> fields) => \"\";\n}\n",
    );
    f.commit("invalid fields");
    let invalid = symbol(
        "InvalidFields",
        "class",
        "public class InvalidFields : Problem",
        (2, 7),
        vec![
            function(
                "InvalidFields",
                "constructor",
                "public InvalidFields(public Map<string, string> fields { get; }) : super(InvalidFields.describe(fields))",
                (4, 4),
                1,
                vec![],
            ),
            symbol("fields", "property", "public Map<string, string> fields", (4, 4), vec![]),
            method("describe", "private static string describe(Map<string, string> fields)", 6, None, vec![]),
        ],
    );
    let describe = call("describe", 4, Some("Shop.InvalidFields"), Some("Shop.InvalidFields.describe"));
    let path = mago_path(&f, &[("Shop/InvalidFields.sharp", document("Shop", vec![invalid], vec![], vec![describe]))]);

    assert_eq!(
        callers(&f, &path, "describe"),
        [("Shop/InvalidFields.sharp".to_string(), "InvalidFields".to_string(), 5, "EXTRACTED".to_string())],
        "the constructor's `: super(…)` holds the call, never the property promoted before it on the same line"
    );
}

/// `file_facts::RESOLVE_CHUNK`: the most files one `get_batch` resolves, so
/// the most one `mago outline` reads.
const CHUNK: usize = 512;

/// The outline the logging `mago` prints for a file: one class, `printf`'s
/// first `%s` its path and the other two its name.
const CLASS_OUTLINE: &str = r#"{"version":1,"language":"sharp","path":"%s","namespace":"","errors":[],"symbols":[{"name":"%s","kind":"class","detail":"public class %s","range":{"start":{"line":0,"character":0},"end":{"line":1,"character":1}},"selectionRange":{"start":{"line":0,"character":13},"end":{"line":0,"character":14}},"visibility":"public","supertypes":[],"attributes":[],"children":[]}],"imports":[],"references":[]}"#;

/// A `mago` with `outline` in the fixture's scratch folder that writes each
/// start's arguments to `mago.log` there and outlines each file as the class
/// its first line, `public class <Name>`, declares, read from stdin or from
/// disk. A second line holding `MALFORMED` prints an outline that is not
/// JSON. On disk, `REWRITE` rewrites the file to `public class After`
/// before it is read, `BREAK` ends the run with an error, and `DROP` prints
/// no outline for the file. The `PATH` that finds it, and the log.
fn logging_mago(f: &Fixture) -> (String, std::path::PathBuf) {
    let bin = f.tmp.join("bin");
    let log = f.tmp.join("mago.log");
    script(
        &bin.join("mago"),
        &format!(
            "echo \"$*\" >> '{log}'\n\
             outline() {{\n  case \"$3\" in *MALFORMED*) echo '{{\"version\": 1, \"symbols\": ['; return ;; esac\n  \
             name=\"${{2#public class }}\"\n  printf '{CLASS_OUTLINE}\\n' \"$1\" \"$name\" \"$name\"\n}}\n\
             [ \"$1 $2\" = 'outline --help' ] && {{ echo 'Usage: mago outline'; exit 0; }}\n\
             [ \"$1 $2\" = 'outline --json' ] || {{ echo \"called as: $*\" >&2; exit 64; }}\n\
             if [ \"$3\" = --stdin-input ]; then\n  {{ read -r first; read -r second; }}\n  outline \"$4\" \"$first\" \"$second\"\n  exit\nfi\n\
             shift 2\nfor file in \"$@\"; do\n  {{ read -r first; read -r second; }} < \"$file\"\n  \
             case \"$second\" in *REWRITE*) printf 'public class After\\n' > \"$file\"; {{ read -r first; read -r second; }} < \"$file\" ;; esac\n  \
             case \"$second\" in *BREAK*) echo 'mago: the batch broke' >&2; exit 3 ;; *DROP*) continue ;; esac\n  \
             outline \"$file\" \"$first\" \"$second\"\ndone\n",
            log = log.display()
        ),
    );
    (path_with(&bin), log)
}

/// Each `mago` start the log holds, as its arguments.
fn starts(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_string).collect()
}

/// The names of the rows `trace read file --json` gives `file`.
fn row_names(f: &Fixture, path: &str, file: &str) -> Vec<String> {
    surface(f, path, file).iter().map(|row| row["name"].as_str().unwrap_or_default().to_string()).collect()
}

#[test]
fn a_cold_build_starts_mago_once_per_chunk_and_every_file_gets_its_rows() {
    let f = Fixture::new();
    let files = CHUNK + 88;
    for at in 0..files {
        f.write(&format!("lib/C{at}.sharp"), &format!("public class C{at}\n"));
    }
    f.commit("classes");
    let (path, log) = logging_mago(&f);

    f.trace_env(&["cache", "build"], &[("PATH", &path)]).ok();
    let started = starts(&log);
    let batches: Vec<&String> = started.iter().filter(|start| start.starts_with("outline --json lib/")).collect();
    assert_eq!(started.iter().filter(|start| *start == "outline --help").count(), 1, "the build is asked about outline once: {started:?}");
    assert!(batches.len() <= files.div_ceil(CHUNK), "one start per chunk of files: {} starts", batches.len());
    assert_eq!(started.len(), batches.len() + 1, "no file starts mago on its own: {started:?}");
    let outlined: std::collections::BTreeSet<&str> = batches.iter().flat_map(|batch| batch.split(' ').skip(2)).collect();
    assert_eq!(outlined.len(), files, "the batches read every file once");

    let listing = f.tmp.join("api.txt");
    f.trace_env(&["api", "lib", "--output", listing.to_str().unwrap()], &[("PATH", &path)]).ok();
    let api = std::fs::read_to_string(&listing).unwrap();
    for at in 0..files {
        assert!(api.contains(&format!("public class C{at}\n")), "C{at}.sharp has its row: {api}");
    }
    assert_eq!(starts(&log), started, "the stored facts answer with no start");
}

#[test]
fn a_file_changed_after_trace_read_it_keeps_the_facts_of_the_bytes_trace_read() {
    let f = Fixture::new();
    let before = "public class Before\n// REWRITE\n";
    f.write("lib/Moving.sharp", before);
    f.write("lib/Still.sharp", "public class Still\n");
    f.commit("moving");
    let (path, log) = logging_mago(&f);

    f.trace_env(&["cache", "build"], &[("PATH", &path)]).ok();
    assert_eq!(std::fs::read_to_string(f.root.join("lib/Moving.sharp")).unwrap(), "public class After\n", "mago rewrote the file before it read it");
    let started = starts(&log);
    assert!(started.contains(&"outline --json lib/Moving.sharp lib/Still.sharp".to_string()), "{started:?}");
    assert!(started.contains(&"outline --json --stdin-input lib/Moving.sharp".to_string()), "the changed file is read from the bytes trace read: {started:?}");
    assert!(!started.iter().any(|start| start.ends_with("--stdin-input lib/Still.sharp")), "an unchanged file keeps its batch outline: {started:?}");

    f.write("lib/Moving.sharp", before);
    assert_eq!(row_names(&f, &path, "lib/Moving.sharp"), ["Before"], "the entry those bytes key holds their own rows");
    assert_eq!(row_names(&f, &path, "lib/Still.sharp"), ["Still"]);
    assert_eq!(starts(&log), started, "the stored entries answer with no start");
}

#[test]
fn a_malformed_outline_in_a_batch_fails_only_its_own_file() {
    let f = Fixture::new();
    f.write("lib/A.sharp", "public class A\n");
    f.write("lib/B.sharp", "public class B\n// MALFORMED\n");
    f.write("lib/C.sharp", "public class C\n");
    f.commit("three");
    let (path, log) = logging_mago(&f);

    let build = f.trace_env(&["cache", "build"], &[("PATH", &path)]);
    build.code_is(2);
    assert!(build.stderr.contains("mago outline failed on lib/B.sharp: unreadable outline"), "{}", build.combined());
    let started = starts(&log);
    assert_eq!(started.len(), 2, "one probe and one batch: {started:?}");
    assert!(started.contains(&"outline --json lib/A.sharp lib/B.sharp lib/C.sharp".to_string()), "{started:?}");

    assert_eq!(row_names(&f, &path, "lib/A.sharp"), ["A"]);
    assert_eq!(row_names(&f, &path, "lib/C.sharp"), ["C"]);
    let failed = f.trace_env(&["read", "lib/B.sharp"], &[("PATH", &path)]);
    failed.code_is(2);
    assert!(failed.stderr.contains("mago outline failed on lib/B.sharp: unreadable outline"), "the stored failure is named again: {}", failed.combined());
    assert!(failed.stdout.contains("L1: public class B"), "the lines still print: {}", failed.stdout);
    assert_eq!(starts(&log), started, "the stored facts and failure answer with no start");
}

#[test]
fn a_batch_that_fails_or_prints_too_few_outlines_is_named_and_each_file_is_read_on_its_own() {
    let cases = [
        ("// BREAK", "mago outline failed on 2 files, lib/A.sharp first: mago: the batch broke"),
        ("// DROP", "mago outline failed on 2 files, lib/A.sharp first: printed 1 outlines for 2 files"),
    ];
    for (marker, named) in cases {
        let f = Fixture::new();
        f.write("lib/A.sharp", "public class A\n");
        f.write("lib/B.sharp", &format!("public class B\n{marker}\n"));
        f.commit("two");
        let (path, log) = logging_mago(&f);

        let build = f.trace_env(&["cache", "build"], &[("PATH", &path)]);
        build.code_is(2);
        assert!(build.stderr.contains(named), "{marker}: the batch's failure is named: {}", build.combined());
        let started = starts(&log);
        assert!(started.contains(&"outline --json lib/A.sharp lib/B.sharp".to_string()), "{marker}: {started:?}");
        assert!(started.contains(&"outline --json --stdin-input lib/A.sharp".to_string()), "{marker}: each file is read on its own: {started:?}");
        assert!(started.contains(&"outline --json --stdin-input lib/B.sharp".to_string()), "{marker}: {started:?}");
        assert_eq!(row_names(&f, &path, "lib/A.sharp"), ["A"], "{marker}");
        assert_eq!(row_names(&f, &path, "lib/B.sharp"), ["B"], "{marker}");
    }
}

#[test]
fn a_second_diff_starts_no_mago_for_a_revision_it_already_read() {
    let f = Fixture::new();
    f.write("lib/Store.sharp", "public class Store\n");
    f.commit("store");
    f.write("lib/Store.sharp", "public class Shop\n");
    let (path, log) = logging_mago(&f);

    f.trace_env(&["diff"], &[("PATH", &path)]).ok();
    let started = starts(&log);
    assert!(started.contains(&"outline --json --stdin-input lib/Store.sharp".to_string()), "the first diff reads the committed side: {started:?}");

    let again = f.trace_env(&["diff", "--json"], &[("PATH", &path)]);
    again.ok();
    assert_eq!(starts(&log), started, "a second diff starts no mago");
    assert!(again.stdout.contains("Shop") && again.stdout.contains("Store"), "both sides still answer: {}", again.stdout);
}

const CLIENT: &str = "namespace App.Http;

public class Client
{
    public static Client make() { return new Client(); }
    public Response post(string path) { return new Response(); }
    public void none() { }
    public Sheet sheet() { return new Sheet(); }
    public Vendor.Http.Response remote() { return null; }
}
";

/// A one-line method on the 0-based `line` whose outline states
/// `return_type`, `null` when it is `None`.
fn method(name: &str, detail: &str, line: i64, return_type: Option<&str>, children: Vec<Value>) -> Value {
    let mut method = function(name, "method", detail, (line, line), 1, children);
    method["returnType"] = return_type.into();
    method
}

/// The outline of `CLIENT`: each method's `returnType` as `mago outline`
/// gives it, a declared type by its full name, which is undotted for a
/// class in no namespace, and `null` for none.
fn client_outline() -> Value {
    document(
        "App.Http",
        vec![symbol(
            "Client",
            "class",
            "public class Client",
            (2, 9),
            vec![
                method("make", "public static Client make()", 4, Some("App.Http.Client"), vec![]),
                method("post", "public Response post(string path)", 5, Some("App.Http.Response"), vec![]),
                method("none", "public void none()", 6, None, vec![]),
                method("sheet", "public Sheet sheet()", 7, Some("Sheet"), vec![]),
                method("remote", "public Vendor.Http.Response remote()", 8, Some("Vendor.Http.Response"), vec![]),
            ],
        )],
        vec![],
        vec![],
    )
}

/// A `.sharp` class `name` in `namespace`, or in none, with one `json`
/// method that returns a built-in, and its outline.
fn json_class(namespace: Option<&str>, name: &str) -> (String, Value) {
    let opening = namespace.map_or(String::new(), |namespace| format!("namespace {namespace};\n\n"));
    let at = if namespace.is_some() { 2 } else { 0 };
    let source = format!("{opening}public class {name}\n{{\n    public Map json() {{ return []; }}\n}}\n");
    let outline = document(
        namespace.unwrap_or_default(),
        vec![symbol(name, "class", &format!("public class {name}"), (at, at + 3), vec![method("json", "public Map json()", at + 2, None, vec![])])],
        vec![],
        vec![],
    );
    (source, outline)
}

/// A repository whose `App\` classes are `.sharp` files under `app/Http/`,
/// `Client` and a `json` class for each of `Response` and `Payload`, with
/// the `json` class `Sheet` in no namespace in `lib/Sheet.sharp` and
/// `source` as `caller`, read through `outline` when it is a `.sharp` file,
/// and the `PATH` that finds a `mago` for them.
fn sharp_http(f: &Fixture, caller: &str, source: &str, outline: Option<Value>) -> String {
    f.write("composer.json", r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#);
    f.write("app/Http/Client.sharp", CLIENT);
    let mut outlines = vec![("app/Http/Client.sharp".to_string(), client_outline())];
    for (namespace, name, file) in [
        (Some("App.Http"), "Response", "app/Http/Response.sharp"),
        (Some("App.Http"), "Payload", "app/Http/Payload.sharp"),
        (None, "Sheet", "lib/Sheet.sharp"),
    ] {
        let (written, outline) = json_class(namespace, name);
        f.write(file, &written);
        outlines.push((file.to_string(), outline));
    }
    f.write(caller, source);
    outlines.extend(outline.map(|outline| (caller.to_string(), outline)));
    f.commit("http classes");
    let outlines: Vec<(&str, Value)> = outlines.iter().map(|(file, outline)| (file.as_str(), outline.clone())).collect();
    mago_path(f, &outlines)
}

const FUNNELS: &str = "namespace App.Flows;

import App.Http.Client;

public class Funnels
{
    public Map viaStatic() { return Client.make().post(\"/c\").json(); }
    public Map viaSheet() { return Client.make().sheet().json(); }
}
";

/// A call reference on the 0-based `line` made on the result of the
/// reference at `receiver_call`.
fn chained(name: &str, line: i64, receiver_call: usize) -> Value {
    let mut chained = call(name, line, None, None);
    chained["receiverCall"] = receiver_call.into();
    chained
}

/// The outline of `FUNNELS`: each chain's first call on `Client`, and each
/// later call on the call before it.
fn funnels_outline() -> Value {
    let make = |line: i64| call("make", line, Some("App.Http.Client"), Some("App.Http.Client.make"));
    document(
        "App.Flows",
        vec![symbol(
            "Funnels",
            "class",
            "public class Funnels",
            (4, 8),
            vec![
                method("viaStatic", "public Map viaStatic()", 6, None, vec![]),
                method("viaSheet", "public Map viaSheet()", 7, None, vec![]),
            ],
        )],
        vec![json!({"path": "App.Http.Client", "alias": null, "range": range(2, 2)})],
        vec![make(6), chained("post", 6, 0), chained("json", 6, 1), make(7), chained("sheet", 7, 3), chained("json", 7, 4)],
    )
}

#[test]
fn a_php_chain_through_sharp_methods_takes_each_declared_return_type() {
    let f = Fixture::new();
    let path = sharp_http(
        &f,
        "app/Flows/Funnels.php",
        "<?php\nnamespace App\\Flows;\nuse App\\Http\\Client;\nclass Funnels {\n    public function viaStatic() { return Client::make()->post('/c')->json(); }\n}\n",
        None,
    );

    assert_eq!(
        callers(&f, &path, "Response::json"),
        [("app/Flows/Funnels.php".to_string(), "viaStatic".to_string(), 5, "INFERRED".to_string())],
        "the chain reaches the json of the class post returns, at the confidence the all-PHP chain gets"
    );
    assert_eq!(callers(&f, &path, "Payload::json"), [], "no other json takes the call");
}

#[test]
fn a_sharp_chain_reaches_the_one_method_each_call_returns_as_a_php_chain_does() {
    let f = Fixture::new();
    let path = sharp_http(&f, "app/Flows/Funnels.sharp", FUNNELS, Some(funnels_outline()));
    let funnels = |caller: &str, line: i64| ("app/Flows/Funnels.sharp".to_string(), caller.to_string(), line, "INFERRED".to_string());

    assert_eq!(
        callers(&f, &path, "Response::json"),
        [funnels("viaStatic", 7)],
        "Client.make().post().json() reaches the json of the class post returns, at the confidence the PHP chain gets"
    );
    assert_eq!(callers(&f, &path, "Payload::json"), [], "no other json takes the call");
}

#[test]
fn a_chain_through_a_class_in_no_namespace_reaches_its_method() {
    let f = Fixture::new();
    let path = sharp_http(&f, "app/Flows/Funnels.sharp", FUNNELS, Some(funnels_outline()));

    assert_eq!(
        callers(&f, &path, "Sheet::json"),
        [("app/Flows/Funnels.sharp".to_string(), "viaSheet".to_string(), 8, "INFERRED".to_string())],
        "the undotted returnType `Sheet` names the class Sheet"
    );
}

#[test]
fn a_receiver_call_that_names_no_earlier_call_fails_the_file_with_the_reason() {
    for receiver_call in [0, 3] {
        let f = Fixture::new();
        f.write("Store.sharp", STORE);
        f.commit("store");
        let mut tree = outline(2);
        tree["references"][0]["receiverCall"] = receiver_call.into();
        let bin = f.tmp.join("bin");
        mago(&bin.join("mago"), &tree, &older_outline());
        let read = f.trace_env(&["read", "Store.sharp"], &[("PATH", &path_with(&bin))]);
        assert_eq!(read.code, 2, "{receiver_call}: {}", read.combined());
        assert!(
            read.stderr.contains(&format!("mago outline failed on Store.sharp: reference 0's receiverCall {receiver_call} names no earlier call")),
            "the reason names the index: {}",
            read.combined()
        );
        assert!(read.stdout.contains("L 5: public class Store"), "{receiver_call}: the lines still print: {}", read.combined());
        assert!(!read.stdout.contains("pick()"), "{receiver_call}: no row of the outline is kept: {}", read.combined());
    }
}

#[test]
fn a_return_type_that_names_no_class_of_the_repository_keeps_the_call_on_a_value() {
    let f = Fixture::new();
    let path = sharp_http(
        &f,
        "app/Flows/Funnels.php",
        concat!(
            "<?php\nnamespace App\\Flows;\nuse App\\Http\\Client;\nclass Funnels {\n",
            "    public function viaNothing() { return Client::make()->none()->json(); }\n",
            "    public function viaVendor() { return Client::make()->remote()->json(); }\n",
            "}\n",
        ),
        None,
    );
    let on_a_value = |caller: &str, line: i64| ("app/Flows/Funnels.php".to_string(), caller.to_string(), line, "AMBIGUOUS".to_string());
    let every_chain = [on_a_value("viaNothing", 5), on_a_value("viaVendor", 6)];

    assert_eq!(callers(&f, &path, "Payload::json"), every_chain, "a null returnType names no class");
    assert_eq!(callers(&f, &path, "Response::json"), every_chain, "Vendor.Http.Response names no class of the repository, so never App.Http.Response");
}

#[test]
fn stats_counts_a_sharp_file_in_a_php_sharp_row_at_its_outlines_complexity() {
    let (f, path) = store();
    let stats = f.trace_env(&["stats", ".", "--json"], &[("PATH", &path)]).ok().view();
    assert_eq!(
        stats["languages"]["PHP#"],
        json!({"files": 1, "lines_of_code": 10, "cyclomatic_complexity": 2}),
        "scc counts the lines as C#, and the outline gives the complexity: {stats}"
    );
    assert_eq!(stats["files"], 1, "{stats}");
    assert_eq!(stats["top_complex"][0]["path"], "Store.sharp", "{stats}");
    assert_eq!(stats["distribution"]["max"], 2, "{stats}");
}

#[test]
fn a_language_whose_files_no_reader_read_carries_no_complexity() {
    let (f, _) = store();
    f.write("app.py", "def go(flag):\n    if flag:\n        return 1\n    return 0\n");
    f.commit("python beside sharp");
    let stats = f.trace_env(&["stats", ".", "--json"], &[("PATH", &path_without_mago())]).ok().view();
    assert_eq!(stats["languages"]["PHP#"], json!({"files": 1, "lines_of_code": 10}), "{stats}");
    assert_eq!(stats["languages"]["Python"]["cyclomatic_complexity"], 2, "{stats}");
    assert!(stats["top_complex"].as_array().unwrap().iter().all(|row| row["path"] != "Store.sharp"), "{stats}");
}

#[test]
fn the_session_start_overview_names_a_missing_mago_once_when_the_repository_holds_sharp_files() {
    let (f, path) = store();
    let input = |session: &str| json!({"session_id": session, "cwd": f.root.to_string_lossy(), "source": "startup"});
    let install = "composer require --dev heyjordanparker/mago-sharp";

    let missing = f.hook("SessionStart", "claude", &input("sharp-without-mago"), &[], &[("PATH", &path_without_mago())]);
    missing.ok();
    let context = missing.context();
    let identity = context.split("## ").find(|section| section.starts_with("Identity")).unwrap_or_else(|| panic!("{context}"));
    assert!(identity.contains("mago: not found") && identity.contains(install), "Identity names the missing mago: {context}");
    assert_eq!(context.matches(install).count(), 1, "the overview names it once: {context}");

    let found = f.hook("SessionStart", "claude", &input("sharp-with-mago"), &[], &[("PATH", &path)]);
    found.ok();
    assert!(!found.context().contains(install), "a mago with outline is not named: {}", found.context());
}

const DOWNLOAD_FAILED: &str = "Downloading mago's binary from https://github.com/heyJordanParker/php-sharp/releases/download/0.8.105/mago-darwin-arm64 failed (curl exited 7). Run it again once the network answers.";

fn mago_offline(f: &Fixture, calls: &str) -> (String, std::path::PathBuf) {
    let stub = f.tmp.join("stub").join("mago");
    mago(&stub, &outline(2), &older_outline());
    let network = f.tmp.join("network");
    let bin = f.tmp.join("bin");
    script(
        &bin.join("mago"),
        &format!(
            "case \"$*\" in {calls}) [ -e '{network}' ] || {{ echo \"{DOWNLOAD_FAILED}\" >&2; exit 75; }} ;; esac\nexec '{stub}' \"$@\"\n",
            network = network.display(),
            stub = stub.display(),
        ),
    );
    (path_with(&bin), network)
}

#[test]
fn a_mago_probe_that_cannot_download_its_binary_is_asked_again_on_the_next_call() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let (path, network) = mago_offline(&f, "*");

    let offline = f.trace_env(&["info", "Store.sharp"], &[("PATH", &path)]);
    assert_eq!(offline.code, 2, "the failure exits 2: {}", offline.combined());
    assert!(offline.stderr.contains(&format!("mago outline failed on Store.sharp: {DOWNLOAD_FAILED}")), "{}", offline.combined());

    std::fs::write(&network, "").unwrap();
    let online = f.trace_env(&["info", "Store.sharp"], &[("PATH", &path)]);
    online.ok();
    assert!(online.stdout.contains("cyclomatic_complexity: 2\n"), "the next call reads the file: {}", online.stdout);
    assert!(online.stdout.contains("pick<TItem : DatabaseEntity>(string key)  // complexity 2"), "{}", online.stdout);
}

#[test]
fn a_mago_outline_that_cannot_download_its_binary_stores_nothing_and_the_next_call_reads_the_file() {
    for args in [vec!["info", "Store.sharp"], vec!["read", "--revision", "HEAD", "Store.sharp"]] {
        let f = Fixture::new();
        f.write("Store.sharp", STORE);
        f.commit("store");
        let (path, network) = mago_offline(&f, "'outline --json'*");

        let offline = f.trace_env(&args, &[("PATH", &path)]);
        assert_eq!(offline.code, 2, "{args:?}: the failure exits 2: {}", offline.combined());
        assert!(offline.stderr.contains(&format!("mago outline failed on Store.sharp: {DOWNLOAD_FAILED}")), "{args:?}: {}", offline.combined());
        assert!(!offline.stdout.contains("// complexity 2"), "{args:?}: {}", offline.stdout);

        std::fs::write(&network, "").unwrap();
        let online = f.trace_env(&args, &[("PATH", &path)]);
        assert_eq!(online.code, 0, "{args:?}: {}", online.combined());
        assert!(online.stdout.contains("// complexity 2"), "{args:?}: the next call reads the file: {}", online.stdout);
    }
}

#[test]
fn a_mago_that_fails_any_other_way_keeps_its_stored_failure_and_starts_no_mago_on_the_next_call() {
    let f = Fixture::new();
    f.write("Store.sharp", STORE);
    f.commit("store");
    let bin = f.tmp.join("bin");
    script(&bin.join("mago"), "[ \"$*\" = 'outline --help' ] && exit 0\ncat >/dev/null\necho 'mago: boom' >&2\nexit 1\n");
    let path = path_with(&bin);
    for call in ["first call", "stored call"] {
        let info = f.trace_env(&["info", "Store.sharp"], &[("PATH", &path), ("TRACE_TIMING", "1")]);
        assert_eq!(info.code, 2, "{call}: {}", info.combined());
        assert!(info.stderr.contains("mago outline failed on Store.sharp: mago: boom"), "{call}: {}", info.combined());
        let started = info.stderr.lines().any(|line| line.starts_with("timing mago outline"));
        assert_eq!(started, call == "first call", "{call}: only the first call starts mago: {}", info.stderr);
    }
}
