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
| `json` | JSON Lines, one object per finding, then a summary object |

Every JSON finding carries, after `message`:

- `severity`: `warning` for a deadline that is due soon, `error` for everything else (the same split as `::warning` and `::error`; an `error` finding is what makes a completed scan exit `1`, unless `--exit-zero`)
- `trigger`: the trigger exactly as written in the tag
- `text`: what text output prints after `path:line: `, without color

`--color auto|always|never` controls color in text output.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | no `error` finding (warnings alone still exit 0) |
| `1` | at least one `error` finding |
| `2` | usage, config, or I/O error, or nothing left that the scan was allowed to read |

`--exit-zero` turns `1` into `0` but leaves `2` alone, so a broken run still fails.
