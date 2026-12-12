# Changelog

## Deprecated

- tracer is deprecated, and the repository is archived. On Claude Opus 5.5, agents restricted to tracer wrote proposals of the same quality as agents using plain shell tools and spent 2.4 times the tokens, a median of 8.19 M against 3.44 M over three runs per arm. Current models narrow their own shell output, so tracer's fuller answers cost more context than they save. 0.12.4 is the last release.

## 0.12.5, never released

- A `trace` that ends before it answers says why on stderr. It used to exit 1 and print nothing in four cases, so cmod's Log showed `trace hook PostToolUse exited 1:` with no cause: the hook's `--deadline-ms` passing, the process that started it ending, the Claude Code process `CLAUDE_PID` names ending, and the reader of its output closing it. Each now prints one line, as `trace: stopped at its --deadline-ms of 8000 ms, when its caller throws the answer away`, and a stopping signal names itself, as `trace: stopped by SIGTERM`.
- The mod names every failure of `trace hook`: an exit with nothing on stderr says so, and an answer that is not JSON is quoted, where it threw a bare JSON parse error.
- The mod runs on `@cmodjs/core` 20.10.0, whose calls wait while the cmod plugin starts, so `the cmod plugin did not hear about its pages and widgets: cmod is installing` no longer shows.

## 0.12.4

- A call frees the agent's session lock before it writes its answer, so whoever reads the answer never holds up another call of that agent. 0.12.3 bounded the symptom: a call waited at most one second for the lock, then answered without recording, so `trace … | trace …` took a second longer and repeated context. Now a call records what it shows, then prints it, and the one-second wait is gone. A call whose stdout has no reader still records nothing.

## 0.12.3

- One agent's `trace` piped into its own `trace` answers, where the two hung for good. `trace grep … --no-trim | trace grep …` held the agent's session lock while it wrote more than a pipe holds, and the reader waited for that lock before it read, so every later `trace` call of that agent queued behind them. One worker had 14 calls stuck, the oldest for 3 hours 43 minutes. A call now waits at most one second for another call's hold on the agent's record, the limit extra context already waits on an index. Past it, the call answers in full, repeating what the agent was already shown, and records nothing.

## 0.12.2

- `trace history --limit N` shows the newest N commits of a branch, a range, a file, or a function. With "Claude reads files only through tracer" on, `git log -1` runs as `trace history --limit 1` and answers with one commit, where it printed 29 commits and their files, about 20,000 characters. `-n N`, `--max-count N`, and `--skip` carry over the same way.
- tracer builds clean under clippy from Rust 1.95.

## 0.12.1

- With "Claude reads files only through tracer" on, a command whose filter the `trace` answer can't show runs as written, where tracer ran its `trace` command without the filter and answered another question. `find . -mmin -20` listed every file, and an agent reported a mass rewrite that never happened. So do `find -iname`, `-newer`, `-size`, or two `-name`s joined by `-o`, `grep -L`, `git grep --cached`, `rg --files --hidden`, `git log --author`, `--since`, `--grep`, or `--all`, `git blame <ref>`, `git diff <ref>`, `git diff -S`, and `git status --ignored`. tracer still leaves out a flag whose effect its answer shows, such as a depth, a count, a format, or an excluded path, and names it in the note.
- `git diff <ref>...HEAD` runs as `trace diff --base <ref>`, the same comparison. `grep -P` reads its pattern as the extended expression it is, where a group or `|` read as a literal character.

## 0.12.0

- With "Claude reads files only through tracer" on, a raw read, search, or listing runs as the nearest `trace` command in the same call, where it was refused and Claude spent a turn typing that command back. Over 70 hours on one machine, 3,712 Bash calls were refused, 7.7% of all of them, each costing a median 5.1 seconds before the next call. The rest of the command line runs as written, and Claude gets a note: `tracer ran <trace command> in place of <command>.`, with each flag that command left out and each filter it dropped. A read inside a `bash -c` script is still refused, and names the command to run outside it.
- A text filter piped after a `trace` command, or after a read tracer ran as one, is dropped, because trace already fits every answer to what Claude Code shows whole; `jq` runs inside trace as `--filter`. `head -N` or `tail -N` after `trace read` of one file reads that window of the file, so `trace read run.log | tail -30` shows its last 30 lines in one call.
- `trace history <revisions>` lists the commits of a range such as `main..HEAD`, or a branch's, each with the files it changed, then every changed file with its facts. A branch shows its newest 29 commits, as `--contains` does, and `trace history` alone shows HEAD's; `--no-trim` shows up to 200. `git log <range>` runs as it, where tracer had no answer for how far a branch is ahead and the refusal dropped the range.
- `--lines` takes `80-130` and `80,130` as well as `80:130`, on `read` and `blame`.
- Every error names the command or flag that fixes it: a missing file names the `trace find` that finds it, an unknown revision says what names one, a symbol a file doesn't declare names the `trace structure` that lists what it does, and two flags that can't combine name the one to keep. `trace history` given a word that is neither a file nor a revision says so, where it said "file not found".

## 0.11.0

- `trace callers` on a `.sharp` declaration lists every call `mago outline` resolved to it, `EXTRACTED`. A call `mago` gave a target reaches the declaration of that full name, else the member its class gets from its traits, then its parents, then its interfaces, as PHP looks it up, so a call through a subclass, a trait, `super.f()`, or `super<X>.f()` lands on the method that runs. A target outside the repository, such as PHP's `ksort` reached through `global.`, gives no caller row. A call with no target keeps PHP's name rules. In php-sharp, the callers check against PHP# 0.8.104 finds all 1,538 calls `mago` resolves but the 21 that are recursion, where 0.10.1 missed 499.
- A PHP# case that carries data, as `case Held(Instant since)`, is a `class` row, so `ParcelState.Declined(why)` is a caller of `Declined` and `held.release()` a caller of the `release` that `Held` declares. A case without data stays a property.
- A property that holds a function, which a `mago` target names, answers `trace callers` with those calls. Every other property still exits 2, because tracer reads no property reads.
- A call in a promoted constructor parameter's default, or in `: super(…)`, names the constructor as its caller, in PHP and PHP#, where it named the promoted property on the same line.
- A file no reader read shows no `cyclomatic_complexity`, `functions`, or `complexity_rank`, where every `.sharp` file without `mago` showed 0, `0`, and `low`. A call that shows such a `.sharp` file, and the session-start overview of a repository holding one, end with one line naming the install command, `mago: not found, so .sharp files show no declarations or complexity. Install it: …`, and exit 0.
- An outline value tracer doesn't know, a new symbol kind, visibility, or reference kind, no longer fails the whole file: an unknown kind is a row of kind `unknown`, as the Language Server Protocol has a client read a `SymbolKind` outside its set.
- `vendor/bin/mago` from PHP# 0.8.105 exits 75 when it can't download its binary, as on a first run offline. tracer names that run once and stores it nowhere, so the first call after the network answers reads every `.sharp` file, where the failure stayed until the next Composer install or `trace cache clear`. `trace doctor` names it too. Any other failure is stored as before.
- `trace stats`, the session-start Identity and Layout, and the `repo_context:` footer count each file at the complexity `trace info` shows, the sum of its functions' complexity, and use `scc`'s number only for a file tracer doesn't parse. Every language's numbers change: `cli/src/commands/read.rs` is 287 in both, where `stats` said 217. The relations index stores each file's complexity, so a warm session start in php-sharp takes 0.45 to 0.63 seconds, where it took 1.15 to 1.33.
- `trace stats` and Identity count `.sharp` files in a `PHP#` row, their lines counted with C#'s comment rules through `scc --count-as sharp:C#`. php-sharp's 1,270 PHP# files were missing from every total. A language whose files no reader read carries no complexity.
- The cache schema moves to 62, so the first call rebuilds.

## 0.10.1

- A project's `mago` reads every `.sharp` file again after any Composer install, such as `composer update heyjordanparker/mago-sharp` to a newer PHP# release. tracer knew that `mago` only by `vendor/bin/mago`, a proxy script Composer leaves the same, so it kept the old build's answers: its failure, or no `outline`. It now also knows it by `vendor/composer/installed.json`, which Composer rewrites on every install.
- `trace callers`, `defines`, `usages`, and the other relations commands take a new `mago` or `ctags` for files whose content did not change, as `trace read` already did. A file a failing `mago` read stayed without declarations in the relations index until its content changed, so `trace defines tryParse` answered "not declared anywhere" while `trace read` showed the method. The cache schema moves to 61, so the first call rebuilds.
- The install guide says `composer require --dev heyjordanparker/mago-sharp` downloads `mago`'s binary on its first run.
- Checked against PHP# 0.8.95: declarations and imports match `mago outline` in every `.sharp` file of php-sharp.

## 0.10.0

- A `.sharp` file, written in PHP#, reads like a PHP file: `trace read`, `structure`, `defines`, `info`, and `api` show its classes, methods, properties, constants, and enum cases as rows, each function with its `// complexity N`, and its imports and call sites reach the relations commands. tracer reads the working tree's `.sharp` files through one `mago outline --json <file>...` per 512 files, and a file at a revision, or one that changed while `mago` read it, through `mago outline --json --stdin-input <file>`, once per file content. It reads its version 1 JSON, the Language Server Protocol's document-symbol tree. It runs the project's `vendor/bin/mago`, the one the Composer package `heyjordanparker/mago-sharp` installs, else the `mago` on `PATH`, which also takes over when the project's has no `outline` or can't run on this machine, as when Composer installed it in a Linux container.
- A cold `trace cache build` of 2,921 `.sharp` files starts `mago` 7 times, where one start per file took 2,922. A `.sharp` file's declarations at a revision are stored, so a second `trace diff` or `trace read --revision` starts no `mago` for the committed side it already read.
- A `mago` that fails, runs past 30 seconds, or prints an outline tracer can't read is named once per run as `mago outline failed on Store.sharp: <reason>`. One unreadable outline in a batch fails only its own file. A batch that fails, or prints another number of outlines than files, is named the same way, and each of its files is then read on its own. The file still prints its lines, every other file answers, and the run exits 2. Installing or replacing `mago` reads every `.sharp` file again, the way a new `ctags` does.
- A `mago` from a PHP# release before 0.8.1, which added `mago outline`, reads like no `mago`: a `.sharp` file prints its lines with no declarations, and nothing fails. tracer asks each `mago` build once whether it has `outline`, so a warm call starts no `mago`.
- `trace doctor` lists `mago` as optional, with its install command, or names the `mago` it found that has no `outline` command and the update that brings it. A missing `mago` never fails the check.
- `trace callers`, `usages`, `dependencies`, `imported_by`, and a window's `calls:` reach across PHP and PHP#, because a PHP# class is the engine class PHP calls. PHP's `use Paging\Store;` and PHP#'s `import Paging.Store;` both resolve through `composer.json`'s PSR-4 map to `Store.php` or `Store.sharp`, so `Store::make()` in PHP lists as an `EXTRACTED` caller of the PHP# method, and the PHP# importer counts in the PHP file's `imported_by`. A class inherits methods from its parent in the other language, as two PHP classes do. Every other language still resolves only with itself.
- A call chain through PHP# methods lists under `trace callers json` as the one `json` it calls, at the confidence an all-PHP chain gets, whether PHP writes it, `Client::make()->post()->json()`, or PHP# does, `Client.make().post().json()`. tracer reads each step's return type from the `returnType` that `mago outline` gives, and which call a PHP# call is made on from its `receiverCall`. A class in no namespace takes a chain too. A method that returns a built-in type or nothing, and a type from outside the repository, name no class, so the call stays a call on a value.
- A batch of `.sharp` files gets one more second for each file it reads, past the 30 seconds one file gets, so a slow but healthy `mago` still reads 512 files in one start.
- `trace callers` keeps a PHP static call on a class whose short name a class in another namespace shares, as `App\Models\User` and `App\Http\Resources\User` do in most Laravel apps. `Report::same()` and `self::same()` resolve to the `Report` the calling file's `use` items name, else the one in its own directory, where two `Report` classes left `same` with no callers. `\PB\Report::same()`, and `Sub\Report::same()` after `use PB\Sub;`, resolve to the class PSR-4 maps that full name to, the way a `use` of it resolves. A static call nothing tells apart lists each candidate `AMBIGUOUS` instead of none.
- A `trace` answer made while the relations index is still building fits in 30,000 characters with its `index: still building` line, one per repository it left out, so Claude Code no longer cuts its end. A hook answer fits its 10,000 the same way. A `trace read` of a long window spent 30,170, of a file in another repository 30,171, of two repositories 30,106, and a hook answer 10,175.

## 0.9.0

- With "Claude reads files only through tracer" on, Claude reads every file through tracer. A raw read, search, or listing of a file or folder is refused whatever its flags, so `grep -m 20`, `head -c 600`, `tail -5`, `awk`, a `sed` script, `find -mtime`, `git log`, `git diff`, `git status`, and a reader piped into `head` or `wc` no longer get past it. The refusal names the nearest `trace` command and what it leaves out: `Left out: -m 30, | head -5`. In the last week's sessions, 1,102 of 1,231 raw reads got past the old rule, which refused a command only when a `trace` command gave the exact same answer.
- A command whose output Claude never reads still runs: one whose output goes to a file, a variable, an `if`, or a program that is not a text filter, such as `curl`, `jq`, or `git apply`. So does one no `trace` command answers: `tail -f`, `sed -i`, `find -exec`, a binary file, and `git diff --no-index`.
- `trace read` has one mode: the file as written, every line numbered, separators and blank lines included. A whole file's leading license header or generated-file notice prints as one line naming the window that shows it, `L1-L14: license header (trace read src/Engine.java --lines 1:14)`. `--raw` is gone, and so is the `--json` query's `raw` key. Agents passed `--raw` on 23% of reads, learned from tracer's own refusals, its help, and its trim markers, because the default read dropped lines without saying so.
- A new session no longer shows tracer error toasts while cmod is still installing, such as `Could not read the tasks it listens under: cmod is installing` and `Changes nothing in session …`. The mod runs on `@cmodjs/core` 6.1.0, so a refusal from an installing cmod counts as a wait, a call nothing answered goes to the Log as a warning, and every toast uses cmod's aligned layout.
- The mod needs cmod 6.1.0 or newer.

## 0.8.3

- A Claude.md reaches Claude through `trace` without the HTML comments Claude Code removes, so a note written for people costs Claude no context. As in Claude Code, a comment on its own lines goes with the blank lines after it, and a comment inside a paragraph or a list item stays.

## 0.8.2

- tracer finds a Claude.md's `@path` imports by reading the Markdown the way Claude Code does, so Claude gets the same imported files through `trace` as through Claude Code. 0.8.1 scanned the lines and disagreed on less common Markdown. It loaded imports Claude Code skips, in an indented code block, an HTML block such as `<details>`, a double-backtick code span, a fence inside a longer fence, and the frontmatter. It missed imports Claude Code loads, such as `**@x.md**`, `~~@x.md~~`, `[@x.md](…)`, `<b>@x.md</b>`, an import after a code span holding `<!--`, and a list item's `` `cat @x.md now` ``. A table, even one without a leading `|`, an image's text, an escaped `\@x.md`, and the lines after a lone tag such as `<checklist>` under a list item import nothing, as in Claude Code.

## 0.8.1

- A Claude.md's `@path` imports reach Claude when it reads code through `trace`. tracer read only its own `@include <path>` form, so a nested doc arrived without the files it imports, such as `@docs/architecture.md`. tracer now follows Claude Code's rules: an `@` at the start of a word outside code and HTML comments, a path relative to the importing doc or from `~/`, `\ ` for a space, text files only, and four hops deep. A project doc's imports stay inside the repository, and `~/.claude/` docs import from anywhere. `@include <path>` is no longer read.
- Pressing Esc no longer shows a tracer error toast. A `trace hook` run that Claude Code stopped because you cancelled the turn showed `The beforeToolResult listener failed` with `trace hook PostToolUse: tracer: $.process.run(…) aborted`. The mod runs on `@cmodjs/core` 5.2.0, so a cancelled run ends quietly, and a run that fails on its own still shows why.
- The mod needs cmod 5.2.0 or newer.

## 0.8.0

- `--no-trim` prints any command's answer untrimmed, in place of `--whole`. Every trimmed answer says so with one word: `[3 of 40 files trimmed to fit — untrimmed: trace grep Cart src --no-trim]`, `[trimmed at L1 of 1 — untrimmed: trace read bundle.js --no-trim]` for a line longer than the budget, and `… 212 commits trimmed — untrimmed: …` in `history --contains`. The `--json` query key is `no_trim`.
- The `TRACER_BUDGET` environment variable is gone. Nothing sizes the 30,000 characters an answer is trimmed to.
- A tracer hook that fails or is cancelled names its real cause, such as `trace hook PostToolUseFailure: tracer: $.process.run(…) aborted`, instead of a made-up `exited 1`.

## 0.7.0

- Claude no longer guesses how much of an answer to read. Every text answer fits the 30,000 characters Claude Code shows whole, and `--budget` is gone, so a `trace` command reads like a `grep`, with no size to choose.
- `--whole` prints any command's answer uncut, and every cut answer ends with the same command with `--whole`. It replaces `--budget 0`, `read --all`, and `history --contains --all`. `list --all` and `cache clear --all` keep their meaning.

## 0.6.3

- The mod runs on cmod 5.0.0 and every newer cmod, and needs at least 5.0.0. Installing or updating tracer asks you to grant nothing, because cmod 5.0 has no permissions. tracer does the same work as before.
- tracer installs on a computer without a GitHub SSH key. Its marketplace lists cmod by its HTTPS address, so Claude Code no longer fails with `Dependency "cmod@tracer" has no git tag satisfying >=5.0.0`.

## 0.6.2

- Reading a Markdown file whose heading repeats its chapter's name, such as `## Usage` under `# Usage`, no longer runs until the CPU limit stops it. It reads at once, with every section under the chapter.

## 0.6.1

- The mod runs on cmod 4.3.0 and every newer cmod, and needs at least 4.3.0. Since 4.3.0, a session reloads tracer by itself after an update, once its running turn ends.
- Every `trace` call stops once it has spent 10 minutes of CPU time, and says so on stderr. A cold build of a 9,000-file repository spends under a minute.
- The index build a hook starts in the background runs at the lowest priority, so it takes only the CPU nothing else is waiting for.
- In a clone that lacks part of its history, such as a partial clone missing a tree, `trace` walks the history once per HEAD instead of on every call. In one 9,000-file partial clone, that took 2.7 seconds off every call.

## 0.6.0

- The mod runs on cmod 4.1.1 and every newer cmod, and needs at least 4.1.1. Since 4.1.0, cmod keeps the notes tracer sends after a compaction out of the conversation you see.
- "Claude reads code only through tracer" is now "Claude reads files only through tracer". It refuses a raw read, search, or listing of any file or folder, in another repository or worktree or outside every repository, not only in the project. It refuses a command only when a `trace` command gives the same answer, and the refusal names that command with the flags that match. A command tracer has no answer for now runs instead of being sent to a command that answers something else: one with a flag such as `tail -f` or `grep -m 1`, an `awk` program, a `sed` substitution, and one whose output goes to a file, a variable, another program, or a test. `eza` and `bat` are refused like `ls` and `cat`, and `cat <file> | grep` like `grep` on the file.
- `trace grep` takes `-o`, each match alone, `-v`, the lines that do not match, `-w`, whole words, and `-x`, whole lines, on the working tree and with `--revision`.
- A subagent's compaction re-sends that subagent's own rules into its own context. Before, it re-sent the main session's rules into the subagent's context.
- A failing `trace hook` shows cmod's error toast, such as `The beforeSessionStart listener failed`, with `trace hook <event> exited <code>: <reason>` as its detail.
- Claude no longer gets the same context twice:
  - The primer leaves out what Claude Code already tells Claude: the working folder, git repository, worktree, platform, shell, operating system, date, the file count the `repo_context:` line carries, and the project rules Claude Code loaded. Its Environment keeps the repository root, when the working folder is below it, and the git user with their email.
  - A compaction no longer re-sends the user rules with `paths:`, because Claude Code loads them back itself at the next file they match.
  - A doc a `trace` command sent is not loaded again by Claude Code when Claude reads a file beside it.
  - A declaration whose header Claude just read, through a Read or in `trace read`'s own lines, shows by line and name.
  - A called function Claude already read whole shows as its file, line, and callers, without its header again.
  - A command that pages a long doc names the docs queued behind it once per context, instead of on every call.

## 0.5.1

- The mod runs on cmod 1.5 and needs it. Its failures show in cmod 1.5's toasts with Retry, Report, and Hide, and a failed install retries on its own.

## 0.5.0

- A hook and a shell `trace` call keep one session record whatever `TMPDIR` each sees, so a fact or a doc one of them showed Claude is not shown again by the other.
- A session in a large repository starts with every primer section that needs no index, before the hook's deadline, instead of an empty primer. The index then builds in the background, one build per user at a time, and the build ends when it finishes or its Claude Code session ends.
- Extra context waits about a second for the relations index and never longer, so one large file still being read no longer holds a hook past its deadline.
- A subagent's `trace` call inside `bash -c`, `xargs`, `find -exec`, `env`, `timeout`, `nice`, `nohup`, `command`, or `exec` is credited to the subagent.
- `trace docs archive`, `--triggering-tool`, and `--triggering-command` are gone. They did nothing.
- `trace api -o <file>` writes the API to a file without line numbers or facts, and `--revision <rev>` reads it from a commit, branch, or tag, so the files of two versions compare line by line.
- `trace api --visibility internal` replaces `restricted`. It adds what the language keeps inside its module or package, and what the author marks internal: an attribute, annotation, or decorator named `Internal`, an `@internal` doc tag, Rust's `#[doc(hidden)]`, or Ruby's `@api private`. Protected members move to `all`. The marks apply wherever tracer reads a file's exports, `read --diff` and `diff --symbols` included.
- `trace api` and `trace tree` list every depth unless `--max-depth N` limits it. `usages` and `dependencies` take `--max-depth N`, still 3 by default. `--depth` is gone.
- `grep --at` and `read --at` are now `--revision`.
- `trace api`, `read`, and `structure` list the files of a folder git ignores when you name it, the way ripgrep does.
- Reading the declarations of a large file through `ctags`, such as a 4 MB stylesheet, takes seconds instead of minutes.
- A clone made with `--filter=blob:none` stores its history the first time instead of walking it on every call, and reads a folder at an old revision in one fetch per 512 files instead of one per file.

## 0.4.0

- With "Claude reads code only through tracer" on, a `trace` command piped into `head`, `grep`, `sed`, `wc`, `jq`, or another filter is refused, because the filter cuts the context tracer fitted. The refusal names the `trace` command alone, or with `--json --filter <expression>` in place of `jq`.
- The mod needs cmod 0.3.0 or later.

## 0.3.0

- One setting, "Claude reads code only through tracer", off by default. With it on, Claude's `grep`, `cat`, `find`, `ls`, and `git blame` reads of the project are refused, and Claude runs the `trace` command the refusal names. A repository turns it on with `{ "tracerOnly": true }` in `.claude/cmods/tracer/options.json`.
- The `budget`, `primer`, `enrich`, and `projectDocs` settings are gone. tracer always sends its context, fitted to the 10,000 characters Claude Code shows of a hook message.

## 0.2.0

- The mod installs on macOS, where `/usr/bin/trace` is Apple's own tool. Claude Code runs the mod's `trace` from cmod's programs folder, and the install no longer stops.
- tracer's settings live in Claude Code's `/config`, and a repository sets them in `.claude/cmods/tracer/options.json`. The `state.json` settings are gone.
- The mod asks for the permissions it uses, and `/mods` turns each one off.
- A `trace` command after a `cd`, such as `cd src && trace read cart.ts`, gets the project docs of the folder it runs in.
- The mod needs cmod 0.2.2 or later.

## 0.1.0

The first release of tracer as its own project.

- `trace` ships as one binary for macOS and Linux, arm64 and x86-64, attached to each GitHub release.
- The tracer mod for Claude Code installs `trace` through cmod and runs it on Claude Code's own events: the repository primer at session start, file facts on Read, Edit, Write, Grep, and Glob, and each project doc once, the first time a `trace` command reaches it.
- `brew install heyJordanParker/tracer/tracer` installs `trace` from this repository's tap.
- `trace docs archive` moves a stopped subagent's record aside, so the mod keeps it without a script of its own.
