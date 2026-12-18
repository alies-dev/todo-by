# Connecting todo-by to other tools

`--format json` prints one object per finding, then a summary (see [Usage](usage.md)). Each finding carries `path`, `line`, `kind`, `message`, `severity` (`error` or `warning`), `trigger`, and `text` (the text format line without its `path:line: ` prefix). Paths start with `./` when you scan the current directory. The recipes below turn that stream into review comments, issues, release notes, and a commit hook.

Every shell part below was run against a throwaway repository, and each recipe says what could not be run. They assume `todo-by` is already on `PATH` (see [CI](ci.md) for a checksum verified download) and `jq` is available, as it is on GitHub's runners.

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
      - uses: reviewdog/action-setup@v1
      # install todo-by here, as in docs/ci.md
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
      # install todo-by here, as in docs/ci.md
      - name: Update the tracking issue
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          set -euo pipefail
          todo-by --online --warn 14 --format json --exit-zero > findings.jsonl
          jq -r 'select(.type == "finding") | "- `\(.path | ltrimstr("./")):\(.line)`: \(.text)"' \
            findings.jsonl > body.md
          title="todo-by: chores that are due"
          number=$(gh issue list --state open --search "\"$title\" in:title" \
            --json number --jq '.[0].number // empty')
          if [ -s body.md ]; then
            if [ -n "$number" ]; then
              gh issue edit "$number" --body-file body.md
            else
              gh issue create --title "$title" --body-file body.md
            fi
          elif [ -n "$number" ]; then
            gh issue close "$number" --comment "Nothing is due any more."
          fi
```

`todo-by` writes to a file instead of a pipe and `set -e` is on, so an exit code `2` (bad config, rejected token, unreadable tree) fails the job instead of passing as "no findings". The `--online` checks need `issues: read`, which `issues: write` includes (add `pull-requests: read` for pull request references). The title search is a text match, so keep the title unique.

To post to Slack instead, replace the `gh` steps with a webhook call (`SLACK_WEBHOOK_URL` is a repository secret):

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
NEXT=2.0.0
todo-by --current-version "$NEXT" --format json --exit-zero \
  | jq -r 'select(.kind == "version-reached") | "\(.path | ltrimstr("./")):\(.line): \(.message)"'
```

```console
shim.ts:1: remove the 1.x config migration
```

`--current-version` overrides every other source, so nothing needs to be tagged yet. Without the `jq` filter the report also lists date tags and other findings that are already due, which are the chores the release does not cause. Drop `--exit-zero` if you want the exit code to gate on any finding at all.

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
