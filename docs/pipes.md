# Connecting todo-by to other tools

`--format json` prints one object per finding, then a summary ([keys in Usage](usage.md#output-formats)). Paths start with `./` when you scan the current directory. The recipes need todo-by 0.6.0 or later (`severity`, `trigger`, and `text`), except recipe 3. The scripts were run locally on a throwaway repository, but the workflows were not run in GitHub Actions. They assume `jq`, which GitHub's runners have.

The workflows call `todo-by` by name, so each one needs this install step (see [CI](ci.md)), which puts the binary on `PATH`:

```yaml
      - name: Install todo-by
        env:
          TODOBY_VERSION: v0.6.0
          TODOBY_SHA256: <the asset's checksum from the release's sha256.sum>
        run: |
          ASSET="todo-by-cli-x86_64-unknown-linux-musl.tar.xz"
          curl --proto '=https' --tlsv1.2 -sSfL \
            "https://github.com/alies-dev/todo-by/releases/download/${TODOBY_VERSION}/${ASSET}" -o /tmp/todo-by.tar.xz
          echo "${TODOBY_SHA256}  /tmp/todo-by.tar.xz" | sha256sum -c -
          tar -xJf /tmp/todo-by.tar.xz -C /tmp
          echo "/tmp/todo-by-cli-x86_64-unknown-linux-musl" >> "$GITHUB_PATH"
```

They check out with `fetch-depth: 0`, because the default version source (`git describe`, see [Version triggers](versions.md)) fails with exit 2 on a shallow checkout when the project has version tags. A shallow checkout is enough only when the version comes from `--current-version`, `TODO_BY_VERSION`, or a `version-cmd` that does not read git history.

## 1. Review comments on added lines (reviewdog)

[reviewdog](https://github.com/reviewdog/reviewdog) comments only on lines the pull request added, so a branch is judged by its own tags and not by the backlog.

```yaml
name: todo-by review
on: pull_request

permissions: {contents: read, pull-requests: write}

jobs:
  review:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          # reviewdog matches the pull request's line numbers, not the merge commit's
          ref: ${{ github.event.pull_request.head.sha }}
          fetch-depth: 0
      - uses: reviewdog/action-setup@v1
      # the "Install todo-by" step from above goes here
      - name: Comment on added tags
        env:
          REVIEWDOG_GITHUB_API_TOKEN: ${{ secrets.GITHUB_TOKEN }}
        run: |
          set -o pipefail
          todo-by --warn 14 --format json --exit-zero \
            | jq -c 'select(.type == "finding") | {
                message: .text,
                location: {path: (.path | ltrimstr("./")), range: {start: {line: .line}}},
                severity: (if .severity == "error" then "ERROR" else "WARNING" end),
                code: {value: .kind}
              }' \
            | reviewdog -f=rdjsonl -name=todo-by -filter-mode=added -fail-level=error \
                -reporter=github-pr-review
```

`--exit-zero` leaves exit 2 alone and `pipefail` carries it out of the pipe, so a broken scan still fails the job. `-fail-level=error` decides the rest: errors on added lines fail, warnings only comment. This job never sees tags that come due on untouched lines, so pair it with the full scan from [CI](ci.md) or recipe 2. Pull requests from forks get a read only token and cannot be commented on.

## 2. Scheduled tracking issue

A scheduled scan catches chores that came due while nobody edited their files. It keeps one open issue current and closes it when nothing is left.

```yaml
name: todo-by schedule
on:
  schedule: [{cron: "0 7 * * 1"}]
  workflow_dispatch:

permissions: {contents: read, issues: write}

jobs:
  scan:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
      # the "Install todo-by" step from above goes here
      - name: Update the tracking issue
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          set -euo pipefail
          todo-by --online --warn 14 --format json --exit-zero > findings.jsonl
          jq -r 'select(.type == "finding") | "- `\(.path | ltrimstr("./")):\(.line)`: \(.text)"' \
            findings.jsonl > body.md
          export TITLE="todo-by: chores that are due"
          number=$(gh issue list --state open --search "\"$TITLE\" in:title" \
            --json number,title --jq '[.[] | select(.title == env.TITLE)][0].number // empty')
          if [ -s body.md ]; then
            if [ -n "$number" ]; then
              gh issue edit "$number" --body-file body.md
            else
              gh issue create --title "$TITLE" --body-file body.md
            fi
          elif [ -n "$number" ]; then
            gh issue close "$number" --comment "Nothing is due any more."
          fi
```

`todo-by` writes to a file, not a pipe, so under `set -e` exit 2 fails the job instead of passing as "no findings". `--online` needs `issues: read` (included in `issues: write`, plus `pull-requests: read` for pull request references). The issue is matched by exact title, so a similar one is never touched.

For Slack, add `SLACK_WEBHOOK_URL: ${{ secrets.SLACK_WEBHOOK_URL }}` to the step's `env` (`set -u` fails on an unset variable) and replace everything after the `jq` call with:

```sh
[ ! -s body.md ] || jq -Rs '{text: .}' body.md \
  | curl -sSf -X POST -H 'Content-type: application/json' --data @- "$SLACK_WEBHOOK_URL"
```

## 3. What will this release trigger?

Before tagging, list the version tags the next version satisfies (it prints `shim.ts:1: remove the 1.x config migration` for the example tag). This works on 0.5.0 too.

```sh
set -o pipefail
NEXT=2.0.0
todo-by --current-version "$NEXT" --format json --exit-zero \
  | jq -r 'select(.kind == "version-reached") | "\(.path | ltrimstr("./")):\(.line): \(.message)"'
```

`--current-version` overrides every other source, so nothing needs to be tagged yet. Without `pipefail` the pipeline returns `jq`'s status and hides a failed scan (exit 2). Drop `--exit-zero` to make error findings fail it too (exit 1); warnings alone exit 0.

## 4. pre-commit

```yaml
repos:
  - repo: https://github.com/alies-dev/todo-by
    rev: v0.6.0
    hooks:
      - id: todo-by
        args: [--offline]
```

pre-commit builds the binary with Cargo, so the machine needs a Rust toolchain, and passes the staged files as paths. `--offline` keeps issue and pull request tags from calling GitHub on every commit. A path named on the command line is scanned even if `.gitignore` or `exclude` would skip it, so exclude files with pre-commit's own `exclude: ^vendor/` instead.

## 5. Job summary table

This step prints every finding as a table, in the log and on the run's summary page. It needs the install step and a `fetch-depth: 0` checkout.

```yaml
      - name: Scan for due tags
        run: |
          status=0
          findings=$(mktemp)
          todo-by --warn 14 --format json > "$findings" || status=$?
          rows=$(jq -r 'def cell: gsub("[\r\n]+"; " ") | gsub("\\|"; "\\|");
            select(.type == "finding") | [
              "`\((.path | ltrimstr("./") | cell)):\(.line)`",
              .severity,
              (.text | cell),
              (if .url then "[link](\(.url))" else "" end)
            ] | "| " + join(" | ") + " |"' "$findings")
          if [ -n "$rows" ]; then
            printf '### todo-by\n\n| Location | Severity | Reason | Link |\n| --- | --- | --- | --- |\n%s\n' \
              "$rows" | tee -a "$GITHUB_STEP_SUMMARY"
          fi
          exit "$status"
```

`todo-by` runs without `--exit-zero`, and `|| status=$?` keeps its exit code: the job fails with 1 on error findings and with 2 on a broken scan, and warnings alone exit 0. There is no pipe from `todo-by`, so the step behaves the same with and without `pipefail`, and the `||` stops `-e` from ending the step before the table is written. A `|` in a path or message is escaped and a line break becomes a space, so a row stays one row. Only `issue-closed` findings (with `--online`) carry a `url`, so only they get a link. For those, add `GH_TOKEN: ${{ github.token }}` to the step's `env` and `issues: read` (plus `pull-requests: read`) to the job's `permissions`, as in recipe 2.
