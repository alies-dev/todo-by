# Usage

```console
todo-by                         # scan the current directory
todo-by src tests               # scan specific paths
git show :app.ts | todo-by -    # scan stdin as a single file (here, the staged app.ts)
todo-by --warn 14               # also warn about tags due within 14 days
todo-by --online                # also check issue tags against GitHub
todo-by --offline               # never check issue tags, overriding the config
todo-by --current-version 2.1.0 # set the version that version tags compare against
todo-by --today 2026-12-31      # pretend it is another day (dry runs)
todo-by --exit-zero             # report, but never fail on findings
todo-by --all --format json     # also list every tag that has not fired yet
todo-by --files                 # list files that would be scanned, then exit
todo-by --dump-config           # print the effective config and its sources, then exit
```

`todo-by --help` lists every option.

## Scanning only changed files

Pass the files a branch changed as paths:

```console
git diff --name-only -z --diff-filter=d origin/main... | xargs -0 -r todo-by
```

`--diff-filter=d` skips deleted files, and `-r` stops xargs from running `todo-by` with no paths, which would scan the whole directory. A path named this way is scanned even if `.gitignore` or `exclude` would skip it. xargs reports any failure of `todo-by` as exit code `123`, so findings and errors look the same to the caller.

Don't pipe the diff itself (`git diff | todo-by -`). Line numbers then point into the diff rather than the files, and removed lines are scanned too, so deleting an overdue tag reports it as overdue.

## Output formats

| `--format` | Output |
|---|---|
| `text` | `path:line: reason: message` (`path:line: reason` when the tag has no message), the default outside GitHub Actions |
| `github` | `::error` and `::warning` annotations whose message is the text line, minus a leading `./` on the path (`docs/dates.md:3: …` where text prints `./docs/dates.md:3: …`), then the summary count on stderr as in text; auto-selected inside GitHub Actions |
| `json` | JSON Lines, one object per finding (and per tag under `--all`), then a summary object |

Every JSON finding carries, after `message`:

- `severity`: `warning` for a deadline that is due soon, `error` for everything else (the same split as `::warning` and `::error`; an `error` finding is what makes a completed scan exit `1`, unless `--exit-zero`)
- `trigger`: the trigger exactly as written in the tag
- `text`: what text output prints after `path:line: `, without color

`--color auto|always|never` controls color in text output.

## Listing tags that have not fired

`--all` also lists every tag that produced no finding, for deadline calendars or a check against another tracker. Findings print exactly as without it. A tag never counts as a finding or a warning, so it never changes the exit code. `--all` works with `text` and `json`; with `github` (including the format picked automatically in GitHub Actions) it is a usage error, since an annotation needs a severity.

In text, a tag prints as `path:line: reason: message`, or `path:line: reason` when it has no message, like a finding. The stderr count adds `N tags`, and leaves it out when no tag was listed:

```text
src/billing.ts:12: pending until 2027-01-31 (in 45 days): drop the old rates
src/api.ts:40: pending until >=v3.0 (current 2.4.1): remove the v1 routes
src/sync.ts:7: #123 not checked: remove the retry once fixed
```

In JSON, a tag is a record in the same path and line order as findings, with these keys in order: `type` (`tag`), `kind`, `status`, `path`, `line`, the kind keys below, then `message`, `trigger` and `text`. It has no `severity`.

| `kind` | `status` | Kind keys |
|---|---|---|
| `date` | `pending` (beyond today and `--warn`) | `date`, `deadline`, `days_until_due` |
| `version` | `pending`, or `unchecked` when no current version could be found (the run still exits 2) | `constraint`, `current_version` (`null` when `unchecked`) |
| `issue` | `open`, or `unchecked`: offline, or no answer because a request to GitHub failed (the run then exits 2) | `reference` |

An issue reference that GitHub answered with an error (not found, no access) is still an `issue-error` finding, not a tag. A tag record does not tell a pipeline that the run failed, so check the exit status, not only the JSON.

Under `--all` the summary object gains `"tags": N`, the number of `type: tag` records; a deadline inside the `--warn` window is a `due-soon` finding, not a tag. A deadline calendar therefore reads both, since every date record that is not overdue carries `days_until_due`:

```console
todo-by --all --format json --exit-zero | jq -r 'select(has("days_until_due")) | [.deadline,.path,.line,.message] | @tsv'
```

`--all` does not turn on `--online`, and `--files` and `--dump-config` ignore it.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | no `error` finding (warnings alone still exit 0) |
| `1` | at least one `error` finding |
| `2` | usage, config, or I/O error, or nothing left that the scan was allowed to read |

`--exit-zero` turns `1` into `0` but leaves `2` alone, so a broken run still fails.
