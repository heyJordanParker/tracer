# How it works

`trace` is one Rust binary. It parses code with tree-sitter grammars compiled into it, and runs `git`, `ripgrep`, `ast-grep`, `scc`, and `universal-ctags` for what they do best, and `mago` for `.sharp` files. Everything it learns about a repository lives in `.tracer-cache/` at the repository's root, which writes its own `.gitignore`.

## Declarations

Each file's declarations come from a tree-sitter extractor for C, Go, Java, PHP, Python, Ruby, Rust, and TypeScript, TSX, and JSX, plus Bash and Lua for complexity. A declaration's row is its own source text, attributes, modifiers, name, parameters, return type, and heritage, with every body elided as `{ … }`. A PHP# `.sharp` file's declarations, imports, call sites, and per-function complexity come from `mago outline`, the Language Server Protocol's document-symbol tree, from the project's `vendor/bin/mago`, else the `mago` on `PATH`, which also takes over when the project's has no `outline` or can't run on this machine. One `mago` start reads up to 512 working-tree files from disk, and a file at a revision goes to `mago` on its stdin. tracer asks each `mago` build once whether it has `outline`, and a `.sharp` file has no declarations under one without it. A language with no extractor falls back to `universal-ctags`.

Cyclomatic complexity is counted per function by walking its tree for decision points: `if`, each loop, each `case` and `catch`, `&&`, `||`, `??`, ternaries, and comprehension clauses. A `.sharp` file takes the complexity `mago outline` counts. `scc` counts the repository's lines and languages once, into a snapshot that a later call recounts only for the files that changed, and counts `.sharp` lines as C#'s. `trace stats` and the session-start overview read the lines from it and each file's complexity from its functions, the number `trace info` shows. Only a file with no functions takes `scc`'s complexity.

## The cache

`.tracer-cache/file/schema<N>/` holds everything one version of the cache format writes:

- **Per-file facts**, keyed by the file's contents and path: its declarations with their visibility, its imports and re-exports, and its complexity. A changed file gets a new entry, and the superseded one is removed.
- **The relations index**: every file's imports, the files that import each file, and where each name is declared and mentioned. A call rewrites it in place, re-reading only the files whose contents moved.
- **The commit index**: the newest 4,000 commits, with every file each one changed. A call after `HEAD` moves reads only the new commits.
- **The tracked-file listing**, with the stamps of every directory and ignore file it read, so a warm call checks stamps instead of walking the tree.

A process holds an index's own lock while it updates that index, so concurrent calls wait for one update and read its result. A cache directory of another format version is removed once nothing has written to it for seven days.

## Answers and context

An answer, such as `trace callers` or `trace reach`, waits for every index it needs and is always complete.

Context, such as the facts a read or a search hit carries, waits about a second for an index that has more than 100 files left to read. A `--json` document waits for every index, as an answer does.

- An index one update behind answers as it is.
- An index nobody has built yet is left out, along with `imported_by`, `imports`, and calls. The call then ends with one line, once per context, naming `trace cache build` to finish it.
- What the call extracted before the second ran out is kept, so the next calls finish the index.

A session's first answer, the primer, builds the index until shortly before its hook deadline, while every section that needs no index is read beside it. In a large repository whose index is not ready by then, the primer arrives without the parts that need it: the most-depended-on files, and the import counts and complexity of the dirty files and top-level folders.

A hook that leaves the index out starts `trace cache build` in the background once it has answered, so a later event finds the index built. One build runs per user at a time, at the lowest priority, so it takes only the CPU nothing else is waiting for. It ends when it finishes or when its Claude Code session ends, whichever comes first.

Every `trace` call, a background build included, stops once it has spent 10 minutes of CPU time and says so on stderr. A cold build of a 9,000-file repository spends under a minute.

## Resolving a symbol

`trace callers` resolves each call site when you ask, from the files the relations index says mention the name. It reads imports the way the language does: PHP's PSR-4 from `composer.json`, TypeScript's `paths` and `baseUrl` from `tsconfig.json`, and Rust's crates, modules, `use` items, and re-exports from `Cargo.toml` and the code. A call resolves only to a declaration in its own language, except that PHP and PHP# resolve with each other: a PHP# class is the engine class PHP calls, so `import Paging.Store;` and `use Paging\Store;` both reach `Store.sharp` or `Store.php` through PSR-4, and a class inherits methods from a parent in the other language. A call chain such as PHP's `Client::make()->post()->json()` or PHP#'s `Client.make().post().json()` follows the class each method states it returns, read from a PHP method's return type and from the `returnType` `mago outline` gives a PHP# method. A PHP# call names the call it is made on through the outline's `receiverCall`. Each site carries a confidence:

- `EXTRACTED`: the code names the declaration, through an import or in the same file.
- `INFERRED`: the name and shape match, and nothing proves another target.
- `AMBIGUOUS`: several declarations could be the target, such as a method called on a value whose type the file never states.

A declaration only its own file can reach, such as a C `static` function, a TypeScript module's unexported function, or a `private` method, is never the target of a call in another file. A file's exports are its top-level declarations its language makes public.

## The session record

When a session id is set, `AGENT_SESSION_ID`, Codex's `CODEX_THREAD_ID`, or Claude Code's `CLAUDE_CODE_SESSION_ID`, `trace` keeps a record per agent at `tracer-<uid>/sessions/<session>/<agent>/record.json` in your user's own temporary folder, whatever `TMPDIR` says, so hooks and shell calls share it: the docs it sent, the files it read and which lines, and a hash of each fact and directory listing line it showed. That record is why a file's facts print once per context and a doc arrives once.

- The record sits outside every repository, so a session that reads several repositories keeps one record.
- A record is saved only after its output is flushed, so a call cut off before its output arrives records nothing as shown.
- Session folders untouched for 7 days are removed.
- `trace docs reset` clears what a context has seen, after a compaction or `/clear`.
- Each subagent's record stays under its own id, so a resumed subagent finds it where it left it.
- A subagent's `trace` call is credited to it wherever the command line runs it: directly, inside `bash -c`, or through `xargs`, `find -exec`, `env`, `timeout`, `nice`, `nohup`, `command`, or `exec`.

## The budget

Every text answer is trimmed to fit 30,000 characters, the longest Bash result Claude Code shows whole. No flag changes the number, so an agent never guesses how much of an answer it needs. The trim cuts detail, never coverage:

1. The files the fewest others import lose detail first.
2. A declaration keeps at least `L<line> name`.
3. A listing too long even for bare paths prints one line per directory, and names how many directories it left out.

A trimmed answer ends with the command that prints it untrimmed, the same command with `--no-trim`.
