# Connecting todo-by to other tools

`--format json` prints one object per finding, then a summary (see [Usage](usage.md)). Each finding carries `path`, `line`, `kind`, `message`, `severity` (`error` or `warning`), `trigger`, and `text` (the text format line without its `path:line: ` prefix). Paths start with `./` when you scan the current directory. The recipes below turn that stream into review comments, issues, release notes, a commit hook, and a job summary.

The shell scripts of the five recipes below were run against a throwaway repository, and each recipe says what could not be run. The install step below was not run. They assume `jq` is available, as it is on GitHub's runners.

**The JSON recipes need the first release after 0.5.0.** Findings in 0.5.0 end at `message`, and `severity`, `trigger`, and `text` arrive in the release after it (see the [changelog](https://github.com/alies-dev/todo-by/blob/main/CHANGELOG.md)). Recipes 1, 2, and 5 read those keys, so install that release or a newer one. Recipe 3 reads only fields that 0.5.0 already has, and the pre-commit hook ships in that same later release.

The workflows below call `todo-by` by name, so the install step from [CI](ci.md) has to put its directory on `PATH` for later steps. Replace the two values with the release you want and the checksum from its `sha256.sum`:

```yaml
      - name: Install todo-by
        env:
          TODOBY_VERSION: vX.Y.Z
          TODOBY_SHA256: sha256 of the asset, from the release's sha256.sum
        run: |
          ASSET="todo-by-cli-x86_64-unknown-linux-musl.tar.xz"
          curl --proto '=https' --tlsv1.2 -sSfL \
            "https://github.com/alies-dev/todo-by/releases/download/${TODOBY_VERSION}/${ASSET}" -o /tmp/todo-by.tar.xz
          echo "${TODOBY_SHA256}  /tmp/todo-by.tar.xz" | sha256sum -c -
          tar -xJf /tmp/todo-by.tar.xz -C /tmp
          echo "/tmp/todo-by-cli-x86_64-unknown-linux-musl" >> "$GITHUB_PATH"
```

Both workflows check out with `fetch-depth: 0`. A shallow checkout has no tags, so the default version source (`git describe`, see [Version triggers](versions.md)) fails with exit 2 in any project that has version tags. The default depth is enough only when the version comes from `--current-version`, `TODO_BY_VERSION`, or a `version-cmd` that does not read git history (`git describe --tags` still needs it).

## 1. Review comments on added lines (reviewdog)

[reviewdog](https://github.com/reviewdog/reviewdog) posts a finding as a pull request comment only when it sits on a line the pull request added, so a branch is judged by its own tags and not by the backlog.

```yaml
name: todo-by review
on: pull_request

permissions:
  contents: read
  pull-requests: write

jobs:
  review:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          # reviewdog filters on the pull request's own line numbers, not the merge commit's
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

`--exit-zero` keeps findings from failing the pipe on their own, so `-fail-level=error` decides: error findings on added lines fail the job, warnings only comment. `--exit-zero` leaves exit code `2` alone and `pipefail` carries it out of the pipe, so a broken scan still fails the job (checked locally: a nonexistent path exits `2`). Tags also come due without anyone touching their line, and this job never sees those, so pair it with the full scan from [CI](ci.md) or recipe 2. Pull requests from forks get a read only token, so this workflow cannot comment on them.

Locally, `-reporter=local -diff="git diff main"` on the same pipe prints only the findings on lines added since `main`. That is how this recipe was checked: the workflow and the `github-pr-review` reporter were not run.

## 2. Scheduled tracking issue

A scan on a schedule catches chores that came due while nobody was editing their files. This job keeps one open issue up to date with the current findings, and closes it when nothing is left.

```yaml
name: todo-by schedule
on:
  schedule:
    - cron: "0 7 * * 1"
  workflow_dispatch:

permissions:
  contents: read
  issues: write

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

`todo-by` writes to a file instead of a pipe and `set -e` is on, so an exit code `2` (bad config, rejected token, unreadable tree) fails the job instead of passing as "no findings". The `--online` checks need `issues: read`, which `issues: write` includes (add `pull-requests: read` for pull request references). The search only narrows the candidates, and the `jq` filter keeps an issue whose title is exactly `$TITLE`, so an unrelated issue with a similar title is never edited or closed.

To post to Slack instead, add `SLACK_WEBHOOK_URL: ${{ secrets.SLACK_WEBHOOK_URL }}` to the step's `env` (the script runs with `set -u`, so an unset variable fails the step) and replace everything after the `jq` call that writes `body.md` with a webhook call:

```sh
if [ -s body.md ]; then
  jq -Rs '{text: .}' body.md \
    | curl -sSf -X POST -H 'Content-type: application/json' --data @- "$SLACK_WEBHOOK_URL"
fi
```

The shell part ran locally with a stub `gh` for the create, edit, and close branches, and `gh issue list --search ... --jq` ran against a public repository. The workflow itself, the real issue calls, and the Slack webhook were not run.

## 3. What will this release trigger?

Before tagging, ask which version tags the next version satisfies:

```sh
set -o pipefail
NEXT=2.0.0
todo-by --current-version "$NEXT" --format json --exit-zero \
  | jq -r 'select(.kind == "version-reached") | "\(.path | ltrimstr("./")):\(.line): \(.message)"'
```

```console
shim.ts:1: remove the 1.x config migration
```

`--current-version` overrides every other source, so nothing needs to be tagged yet. Without the `jq` filter the report also lists date tags and other findings that are already due, which are the chores the release does not cause. `pipefail` matters here: without it the pipeline returns `jq`'s status and hides a failed scan (exit `2`). With `--exit-zero` only exit `2` fails the pipeline. Drop `--exit-zero` to make error findings fail it too (exit `1`); warnings alone still exit `0`.

## 4. pre-commit

The repository ships a [pre-commit](https://pre-commit.com) hook. Add it to `.pre-commit-config.yaml`:

```yaml
repos:
  - repo: https://github.com/alies-dev/todo-by
    rev: main # pin a release tag that ships .pre-commit-hooks.yaml
    hooks:
      - id: todo-by
        args: [--offline]
```

pre-commit builds the binary with Cargo the first time, so the machine needs a Rust toolchain. It passes the staged file names to `todo-by` as paths.

- A path named on the command line is scanned even if `.gitignore` or `todo-by.toml`'s `exclude` would skip it, so a staged vendored or generated file is checked. Use pre-commit's own `exclude` (a regular expression such as `exclude: ^vendor/`) on the hook instead.
- `--offline` keeps issue and pull request tags from calling GitHub on every commit. The scheduled and CI jobs can check them with `--online`.
- Binary files never reach `todo-by`, because the hook only takes files pre-commit types as `text`.

`pre-commit try-repo <path to a checkout> todo-by --files app.ts` runs the hook before a release exists, provided `.pre-commit-hooks.yaml` is committed or staged there.

## 5. Job summary table

The job log lists findings among other output. This step prints every finding as a table, both in the log and on the run's summary page. It needs the install step from above and a checkout with `fetch-depth: 0`.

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

`todo-by` runs without `--exit-zero`, and `|| status=$?` keeps its exit code through the table step: the job fails with `1` on error findings and with `2` on a broken scan (bad config, unreadable tree), and warnings alone exit `0`. The script has no pipe from `todo-by`, so it behaves the same under both GitHub shells: a step without `shell:` runs `bash -e {0}`, while `shell: bash` adds `-o pipefail`. The `||` is what stops `-e` from ending the step before the table is written. The `json` format writes the `url` key only on `issue-closed` findings, so that is the only row with a link. A `|` in a path or message is escaped to `\|` so it stays in its cell, and a line break in either becomes a space so it cannot start a new row. When nothing is found, or the scan fails before reporting, nothing is written to the summary. To also list closed issue references, add `--online`, `GH_TOKEN: ${{ github.token }}` in the step's `env`, and `issues: read` in the job's `permissions` (plus `pull-requests: read` for pull request references), as in recipe 2.

The script ran locally under both `bash -e` and `bash -eo pipefail` with a temporary `GITHUB_STEP_SUMMARY`: findings with a `|` in a message and in a path, a warning only run (exit `0`), no findings, and a nonexistent path (exit `2`). The link column and the line break handling were checked with a stub that prints an `issue-closed` record in the shape the real binary emits, because `--online` was not run. The workflow and the summary page were not run.
