# Commands

`trace <command> --help` prints every option of a command. This page groups the commands by the question each one answers.

## Options every command takes

| Option | What it does |
|---|---|
| `-C <dir>` | Runs as if `trace` started in `<dir>`, the way `git -C` does. It goes before the command, because `trace grep -C <n>` is ripgrep's context. |
| `--no-trim` | Prints the answer untrimmed. Text output otherwise is trimmed to fit 30,000 characters, the longest Bash result Claude Code shows whole: the trim cuts detail, never a file or a declaration, and the last line names the command with `--no-trim`. |
| `--json` | One JSON document, `{query, context, results, counts}`: rows in `results`, each file's facts in `context.files`, totals in `counts`. |
| `--filter <jq>` | Runs a jq program over the `--json` output, in-process, in place of piping into `jq`. |
| `--agent <id>` | The agent whose session record the call reads and writes, in place of `TRACER_AGENT_ID`. |

Every path argument takes several paths, and a directory names the files under it.

## Orient

| Command | Answers |
|---|---|
| `trace context` | The repository primer: languages, layout, test and script folders, git state, and the most-depended-on code. |
| `trace context <file> [--offset N] [--limit N]` | One file's facts and the declarations of the lines read. |
| `trace stats [<path>]` | Lines of code, languages, and the complexity distribution, with one row per directory. |
| `trace list <dir> [--recent] [--limit N]` | One directory level from the disk, ignored files included, with size, code, and git columns. |
| `trace tree <path> [--max-depth N]` | The file tree with each file's complexity rank, every depth unless `--max-depth` limits it. |
| `trace info <paths> [--brief]` | A file's or directory's structure, complexity, importers, and imports. |
| `trace api <paths> [--visibility public\|internal\|all] [--imported] [--max-depth N] [-g <glob>] [--revision REV] [-o FILE]` | The API of files and folders: each file's purpose, then every declaration and re-export the visibility reaches, each header whole. `internal` adds what the language keeps inside its module or package and what the author marks internal: an `Internal` attribute, annotation, or decorator, an `@internal` doc tag, Rust's `#[doc(hidden)]`, or Ruby's `@api private`. `all` adds protected and private members and every import. `--revision` reads a commit, branch, or tag. `-o` writes the API to a file without line numbers or facts, so the files of two versions compare line by line. |
| `trace structure <paths>` | Every declaration of each file: classes, functions, properties, imports, exports. |

## Search

| Command | Answers |
|---|---|
| `trace grep <pattern> [paths] [-i] [-o] [-v] [-w] [-x] [-t type] [-g glob] [-C n] [-U] [-l \| -c] [--revision REV]` | Text matches through ripgrep, each under the declarations that hold it. Takes ripgrep's own flags, and `-e <pattern>` for a pattern that starts with `-`. `-o` prints each match alone, `-v` the lines that do not match, `-w` matches whole words, and `-x` whole lines. |
| `trace pattern <pattern> -t <lang> [paths]` | Structural matches through ast-grep, grouped the same way. |
| `trace find <pattern> [bases] [--type f\|d] [--sort complexity\|recent\|path]` | Files or directories by name or path glob, with their facts. |
| `trace logs [<pattern>] [--path P] [--file GLOB] [--since WHEN] [--until WHEN] [--around N]` | Timestamped log entries, ignored files included, a stack trace kept whole, `.gz` rotations read. |

## Symbols

| Command | Answers |
|---|---|
| `trace defines <symbol>` | Every declaration of the symbol. `Class::method` or `Class.method` picks one of several. |
| `trace callers <symbol>` | Every call site of the symbol, each with its confidence: `EXTRACTED`, `INFERRED`, or `AMBIGUOUS`. |
| `trace usages <symbol> [--max-depth N]` | What depends on the symbol, transitively, 3 levels deep unless `--max-depth` sets another limit. |
| `trace usages --path <P>` | The most-depended-on files in `P`. |
| `trace dependencies <symbol> [--max-depth N]` | What the symbol depends on, transitively, 3 levels deep unless `--max-depth` sets another limit. |
| `trace dependencies --path <P>` | The files in `P` that depend on the most others. |

If A imports B, B is a dependency of A, and A is a usage of B.

## Read

| Command | Answers |
|---|---|
| `trace read <paths>` | Whole files as written, with line numbers and a license header folded to one line, fitted to 30,000 characters. A cut read ends with the command for the next window. |
| `trace read <file> --method <name>` | One function or method. |
| `trace read <file> --lines L1:L2` | A line range, also written `L1-L2` or `L1,L2`. |
| `trace read <file> --between START END` | The section between two anchors. |
| `trace read <file> --revision <REV> [--diff]` | The file at a commit, or its difference from that commit. |
| `trace read <file> --no-trim` | Every line, untrimmed. |

A windowed read adds a `calls:` block: each function the window calls, with its source when it is short and the session has not read it, and its other call sites.

## Change and history

| Command | Answers |
|---|---|
| `trace status [--state added\|renamed\|modified\|deleted\|untracked]` | The working tree's changed files, the most-imported first. |
| `trace diff [paths] [--base REV] [--symbols]` | What changed as lines, with the declarations each change touched: `changed`, `removed`, `added`, and `touches`. |
| `trace history [<revisions>] [--limit N]` | The commits of a range such as `main..HEAD`, or a branch's, HEAD's by default, each with the files it changed, and every changed file with its facts. `--limit N` shows the newest N, here and for a file or a function. |
| `trace history <file> [<symbol>]` | A file's commits, or one function's line history. |
| `trace history --contains <text> [--regex] [--no-trim]` | The newest 29 commits that added or removed the text, then the oldest, each with the lines and the declaration it changed. `--no-trim` lists every commit. |
| `trace history --commit <REV>` | One commit in full: message, author, parents, files, and changed lines. |
| `trace blame <file> [<symbol>] [--lines L1:L2]` | Blame collapsed into regions, each with its commit subject. |

## Project docs

`trace docs` serves the `CLAUDE.md`, `AGENTS.md`, and `.claude/rules/` files that govern a path, and records what it sent, so a doc reaches an agent's context once. In a session, every command that takes paths also prints those docs after its answer, in what the answer leaves of its 30,000 characters, at most 10,000 characters, and names the rest under the `trace docs` command that sends them. `--json` carries no docs.

| Command | Answers |
|---|---|
| `trace docs <paths> [--skip PATH]` | The docs of each path not yet loaded in this context, nearest first. |
| `trace docs <path> --graph` | The repository's whole docs graph, with `@path` import edges and path-scoped rules. |
| `trace docs status [<path>]` | What this context has loaded, and from where. |
| `trace docs prime [<files>]` | Records docs the harness loaded itself, so tracer never sends them. |
| `trace docs reset` | Forgets what this context loaded, after a compaction or `/clear`. |

## Hooks

| Command | Answers |
|---|---|
| `trace hook <event> --harness claude\|codex --deadline-ms <n> [--tracer-only]` | Everything tracer does on a harness's hook event. It reads the hook's input as JSON on stdin and prints the hook's answer as JSON on stdout: extra context, a rewritten tool input, such as a raw read run as its `trace` command, or a refusal. [Claude Code](claude-code.md) runs it through the tracer mod, and Codex runs it from one hook line per event. |

## Install and cache

| Command | Answers |
|---|---|
| `trace doctor` | Checks `git`, `ripgrep`, `ast-grep`, `scc`, and `universal-ctags`, and prints the install command for each one missing. It lists `mago`, which reads `.sharp` files, as optional. |
| `trace cache build [<path>]` | Builds the per-file facts, the relations index, and git activity ahead of the first query. |
| `trace cache stats` | The cache's entries and size. |
| `trace cache clear [--all]` | Empties the per-file cache, or with `--all` the whole `.tracer-cache/`. |

## Environment

| Variable | What it does |
|---|---|
| `AGENT_SESSION_ID` | The session whose record `trace` reads and writes. `CODEX_THREAD_ID`, then `CLAUDE_CODE_SESSION_ID`, stand in when it is unset. Without a session, `trace` records nothing. |
| `TRACER_AGENT_ID` | The agent within the session, `root` by default. |
| `TRACE_TIMING` | Set to `1` to print one timing line per phase to stderr. |

## Exit codes

| Code | Meaning |
|---|---|
| `0` | The command answered, including a search with no matches. |
| `2` | A path, symbol, or revision was not found. The message on stderr names what was missing. |
| `1` | Anything else failed. |
