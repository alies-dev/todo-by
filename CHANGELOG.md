# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Every JSON finding gains three keys after `message`: `severity` (`warning` for a deadline due soon, `error` otherwise, the same split that picks `::warning` or `::error` and decides whether findings exit 1), `trigger` (the trigger exactly as written, whatever its kind), and `text` (the text format line without its `path:line: ` prefix and without color). A consumer no longer has to rebuild the human-readable line or know which key holds the trigger for each kind. Existing keys keep their names, order and bytes.
- `--all` also lists the tags that have not fired: a deadline beyond today and the warn window, a version constraint not yet reached (or not checkable when no current version is found), and an issue that is still open or was not checked. Text prints each as a line with its own reason and adds a tag count to the stderr summary; JSON emits `"type":"tag"` records with a `status`, in the same order as findings, and the summary gains `tags`. Tags never count as findings, so the exit code is unchanged. `--all` is refused with the `github` format, which has no annotation for something that did not fire.
- The repository is now usable as a pre-commit hook: `.pre-commit-hooks.yaml` defines a `todo-by` hook that checks the files being committed, and [docs/pipes.md](https://github.com/alies-dev/todo-by/blob/main/docs/pipes.md) shows the configuration next to recipes for reviewdog, a scheduled tracking issue, and release checks.

### Changed

- `--format github` annotations carry the whole finding in their message: `path:line: reason: message`, the same line the text format prints, and the title is just `todo-by`. GitHub prints only an annotation's message in the job log, so the log used to show the bare tag message, with no path, line, reason or sign of which tool raised it. The summary count (`2 findings, 1 warning`) is now printed on stderr in github format too, as it is in text. Annotation paths lose the leading `./` a scan of `.` gives them; text and JSON paths are unchanged.

### Fixed

- A tag with no message no longer prints a dangling `: ` in text output: the line ends at the reason.
- Issue links to other trackers are reported instead of being sent to GitHub or ignored. A GitLab issue link (`/-/issues/N`) read as a GitHub repository named `-`, and with `--online` went to `gh` as if the GitLab host were a GitHub Enterprise instance; GitLab merge requests and work items, Jira (`/browse/KEY-N`), Gitea and Forgejo (`/pulls/N`) and Bitbucket (`/pull-requests/N`) links were silently prose. Each now gets one finding naming its tracker as unsupported, offline as well as online, and none of them reaches the network. A GitLab route counts when `-` comes directly before it and the number, with any page after (`/-/merge_requests/N/diffs`); `/pulls/N` and `/pull-requests/N` count after an owner and a repository, with at most one page after (`/files`, `/overview`). On gitlab.com, codeberg.org and bitbucket.org, with or without a port, an `issues`, `pull`, `pulls`, `pull-requests`, `merge_requests` or `work_items` segment followed by a number is reported wherever it sits in the path, so `/o/r/issues/N` there no longer passes for a GitHub Enterprise link.
- A github.com link spelled `owner/repo/pulls/N`, which used to be silently prose, is reported with the `/pull/N` URL to write. An issue link whose owner or repository is `-` is reported as invalid instead of being looked up.
- With `--online`, a bare issue number in a checkout whose `origin` or `upstream` is on gitlab.com, codeberg.org or bitbucket.org (their `altssh.` hosts, a port, or a trailing dot included, whatever the repository path) is reported with the fix to apply (a GitHub issue URL, or the `repo` config key) instead of going to `gh` for that host, which, as the checkout's own remote host, was also handed the GitHub tokens in the environment. Offline it is counted as not checked, as before.
- A git remote's host is read from its authority only, which ends at the path, a query or a fragment. An `@` later in the URL (`https://gitlab.com/team/app@other.example/team/app.git`, or `https://gitlab.com?ref=@other.example/...`) made the remote name the host after it, which was then trusted with the environment tokens.

## [0.5.0] - 2026-08-26

### Changed

- Hidden files and directories are scanned by default. Being hidden is no longer a reason to skip anything: the ignore files and the `exclude` config key decide alone, which is what "everything git would track" already claimed. A tag in `.github/workflows` (a pinned action version, a step commented out until a fix lands) was silently never checked, which is the exact failure this tool exists to prevent. Repositories that keep tags in dotfiles will see findings they did not see before, and `exclude` is how to quiet a large dotted directory that `.gitignore` does not cover. The `todo-by . .github` idiom, which named the dotted directory because that was the only way to reach it, is now redundant and harmless: overlapping roots report their shared files once.
- `--hidden` asks for what now always happens, so it does nothing. It is still accepted, so a CI job already passing it keeps working, and it no longer appears in `--help`. Passing it prints a deprecation notice on stderr naming the release that removes it, 1.0. Notices are collected during parsing and printed once, before any finding, so the next retired flag costs a line rather than a design.

### Fixed

- Overlapping roots no longer report their shared files once per covering root. `todo-by . src` walked `src` twice and printed every finding under it twice; each file is now reported exactly once, under the deepest root that covers it, in either argument order. A root named explicitly keeps its root semantics through the overlap: a gitignored directory passed alongside its ancestor is still scanned in full, exactly as it is alone. An exact repeat of the same place collapses to one walk, and when the repeated spellings differ, a spelling the scan would refuse as version control metadata (a symlink under `.git`, say) never wins the collapse over one it will actually walk, so which spelling came first cannot decide whether the directory is scanned at all.
- `todo-by --files -` exits 2 and says why, instead of printing nothing and exiting 0. `--files` lists walked paths and never reads stdin, so a run given only `-` has nothing it could list, and its empty output must not pass for a clean listing.
- A file is recognized as binary before it is read in full, not after. `scan_file` read the whole file and only then asked whether its first 8 KiB looked binary, so a multi gigabyte artifact was fully resident before the check that exists to skip it, and with the walk running one scan per worker thread, several could be resident at once. The detection prefix is read first now, and the rest of the file only once that prefix reads as text, so peak memory tracks the largest text file rather than the largest file. Scanning a 680 MB Rust `target` directory falls from 88 MB peak resident to 11 MB, and a tree holding one 2 GB binary from 2.05 GB to 3.8 MB. Piped input goes through the same reader now, so `cat big.bin | todo-by -` falls from 207 MB to 3 MB on a 200 MB input instead of keeping the old behavior. It also stops reading there, the way `head` does, so under `set -o pipefail` the writer's `SIGPIPE` becomes the pipeline's status even though `todo-by` exited cleanly. Only a binary source larger than the pipe buffer reaches that, since text is still read to the end. What counts as binary is unchanged, and so is throughput on the benchmark corpus.
- A reader that stops reading no longer crashes the run. `todo-by --files | head -4`, `less` quit on the first page, `grep -q` that already matched: each closes the pipe, and the next `println!` panicked, printing a crash report and exiting 101 (or aborting, in a release build). It fired only once the output outgrew the pipe buffer, so a small tree never saw it and a large one always did. Output now stops where the reader stopped, and the run keeps the exit code it had already earned, so `todo-by | head -1` under `set -o pipefail` still fails a job that has overdue tags. Any other write failure, a full disk among them, now exits 2 instead of panicking as well, which is the code the contract already gave it. Diagnostics on stderr are covered too, so `2>&1 | head` is safe; one that cannot be written is dropped rather than escalated, since a run must not be judged on whether anyone was still listening to it.
- Version control metadata is never walked, with or without `--hidden`. `.git` accounted for 97% of the files a `--hidden` scan read in this repository, and worse, `.git/COMMIT_EDITMSG` and `.git/logs` hold commit messages: a commit that merely discussed a tag read to the scanner exactly like the tag itself. `.hg` and `.jj` keep the same text, and encoding it (as `.jj` does) does not hide it, since a description sits uncompressed inside its record and reads to a scanner working on plain text exactly like the tag it was describing. `.svn/pristine` keeps whole copies of tracked files on top of that, as does `.jj` on its non-default backend, which turns every real finding into a duplicate at a path nobody can edit. All four are matched by name, so a submodule's or a nested checkout's metadata goes too, as does the `.git` file a worktree gets in place of a directory. Naming one as a path argument does not reach it either, nor does running from inside it, nor does a symlink pointing into one or sitting inside one. A root dropped for this reason is named on stderr, and a run left with nothing else to read exits 2, since a scan that could not run must not look like a scan that found nothing. Stdin counts as something to read, so `todo-by - .git` still reports what it found on stdin and exits on that.

## [0.4.0] - 2026-08-26

### Added

- Issue triggers: a tag can fire when a GitHub issue or pull request closes. Write `#123` for the repository the git remote points at, or a full issue or pull request URL for any other repository or host. `owner/repo#123` is rejected rather than accepted, since the URL already says the same thing and can also name a host. Any state other than open fires, `merged` included; the close reason is never requested and never inspected.
- The issue spellings other tools accept (`owner/repo#123` and `GH-123`, which GitHub autolinks, and `repo#123`, which phpstan-todo-by takes) are reported rather than ignored, each naming the accepted spelling; the cross repository form quotes the exact URL to write instead. A token carrying neither marker (a `#` with a digit behind it, or the `GH-` form) stays prose, so a project matching on `todo` does not have every undated TODO reported.
- Issue URLs may carry a fragment or a query, so a comment permalink pasted straight from GitHub (`.../issues/123#issuecomment-456`) names issue 123 rather than being ignored as prose.
- `--online` (and the `online` config key, with `--offline` to override it) gates every network call. Without it, issue tags are left unchecked and reported once on stderr, with no findings and no change to the exit code. The check runs only when the scan actually found an issue tag, so a tree of date tags stays hermetic.
- Issue lookups go through `curl` when `GH_TOKEN` or `GITHUB_TOKEN` is set and the target is github.com (the token travels in curl's config file on stdin, never in argv or on disk, with a timeout of 30 seconds), and through `gh` otherwise, which authenticates from its own keyring. An environment token is never sent to any other host, since a tag names its own host and a tag is repository content. References are batched into one GraphQL request per host, up to 100 at a time.
- `repo` config key (`owner/name`): the repository bare `#123` references resolve against. Without it the git remote decides, and two remotes that disagree (a fork checkout) are reported rather than guessed at.
- `online` and `repo` config keys, plus boolean values in the config parser.

### Changed

- Minimum supported Rust version raised from 1.85 to 1.88. The `ignore` dependency declares `rust-version = "1.88"` from 0.4.31 on, so 1.85 no longer resolves a working dependency set.

### Fixed

- Flags that take no value now reject one instead of discarding it. `--exit-zero=false` parsed as the flag plus an ignored `"false"` and then did the opposite of what was written; the same held for `--hidden`, `--files` and `--dump-config`.
- A trigger written flush against an HTML comment closer, with no space before the `-->`, left a stray `->` at the head of the finding's message. The closer is now stripped from the message the way it was already kept out of the trigger span.

## [0.3.0] - 2026-07-26

### Added

- Version triggers: a tag can fire when the project reaches a version instead of on a date. Write the version with a lowercase `v` (`v2.0`, or `v2026.01` for calendar versions) to mean "that version or later", or with an explicit comparator (`>=v2.0`, `>v2.0`). `<`, `<=`, `=`, `==`, `^`, and `~` are recognized and reported as invalid rather than silently ignored, since this tool cannot fire on a version that is never released or one held below a ceiling.
- Current version resolution, run once per scan and only when a version tag is actually found: `--current-version`, then `TODO_BY_VERSION`, then the `version-cmd` config key (a shell command, run in the config file's directory), then `git describe --tags --abbrev=0`. A resolved version keeps only its tag: the markers `git describe` adds for commits past the tag (`-4-gabc123`) and for a dirty tree (`-dirty`) are stripped, since semver reads them as a pre-release sorting below the release they came from, which would make a commit past `v1.2.3` count as never having reached it.
- `version-cmd` config key, for projects whose version lives in `package.json`, `composer.json`, or anywhere else git tags do not cover.

### Changed

- **Breaking.** A year on its own (a tag reading just `2026`) is no longer a deadline meaning December 31 of that year. Deadlines now need at least a month, written with dashes (`2026-12`). A bare digit-leading token reads as a version constraint now, and a lone year cannot be told apart from a one-component version. Existing year-only tags are reported as errors naming both replacements (`2026-12` for the deadline, `v2026` for the version), so upgrading surfaces every one of them instead of quietly changing when they fire.
- **Breaking.** A version written in a tag needs a lowercase `v`. A bare number (`2.0`, `>=2.0`, `2026.09.01`) is no longer a version trigger, and is reported as an error quoting the marked spelling to write instead. The marker is what separates a version from a date, and without it a tag sitting in prose reads two ways at once: `2026.09.01` is both a dotted deadline and a calendar version, `12.5.2026` is both a day-first date and a three-component version, `3.5` is both a constraint and the start of "3.5 hours of work". Guessing wrong on any of those fails silently, since a constraint the project never reaches produces no finding at all, which would bury the chore instead of surfacing it. Dates keep their own marking, the dashes they always had.
- The current version is unaffected by that rule: `--current-version`, `TODO_BY_VERSION`, `version-cmd`, and `git describe` all still accept a bare `1.2.3`, since those strings come from the project rather than from a tag author.

## [0.2.1] - 2026-07-12

### Added

- Homebrew install: `brew install alies-dev/todo-by/todo-by`. The repository doubles as its own tap, and the formula is regenerated from the release checksums after each release.
- Declared minimum supported Rust version (`rust-version = "1.85"`), enforced in CI.

## [0.2.0] - 2026-07-10

### Added

- `--warn <days>` (or `warn = N` in the config file): tags due within N days are reported as warnings (yellow in text output, `::warning` annotations in GitHub Actions) and exit 0, so deadlines appear in CI before they start failing it.
- `--exit-zero`: report-only mode for scheduled inventory jobs and gradual adoption.
- `--format json`: JSON Lines output, one object per finding plus a trailing summary record. The schema is additive-stable.
- GitHub Actions auto-detect: when `GITHUB_ACTIONS=true` and no `--format` is given, the github format is selected automatically.
- `--color auto|always|never`, honoring `NO_COLOR`, `TERM=dumb`, and TTY detection.
- stdin scanning: `todo-by -` scans standard input (for example `git diff | todo-by -`).
- Config file `todo-by.toml` (or `.todo-by.toml`), discovered from the current directory upward. Keys: `warn`, `exclude` (gitignore-style globs on top of `.gitignore`), `tags` (replaces the default tag list). Precedence: flags, then `TODO_BY_FORMAT` / `TODO_BY_WARN`, then the config file.
- Introspection flags: `--files` lists what would be scanned, `--dump-config` prints the effective config and its source.

### Changed

- The exit code contract is now documented: 0 clean (warnings alone stay 0), 1 findings, 2 usage, config, or IO error.

## [0.1.0] - 2026-07-09

Initial release.

### Added

- Scanner for `todo-by <date>` tags in any file type: byte-level, case-insensitive, no language grammars.
- Three date precisions: `2026` (due Dec 31), `2026-09` (due last day of month), `2026-09-01`. Impossible dates such as `2026-02-30` are reported as `invalid-date` findings so typos cannot silently postpone a deadline.
- Parallel directory walking with full gitignore semantics (nested `.gitignore` files, negation, `**` globs), also outside a git repository. Hidden files, binaries, and symlinks are skipped; explicitly named files are always scanned.
- Output formats: `text` for humans, `github` for workflow annotations.
- Exit codes: 0 clean, 1 findings, 2 error.
- `--today` to override the clock for testing and dry runs.

[Unreleased]: https://github.com/alies-dev/todo-by/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/alies-dev/todo-by/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/alies-dev/todo-by/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/alies-dev/todo-by/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/alies-dev/todo-by/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/alies-dev/todo-by/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/alies-dev/todo-by/releases/tag/v0.1.0
