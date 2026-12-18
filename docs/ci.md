# Running todo-by in CI

Download the prebuilt musl binary, verify its checksum, run it. No toolchain, no compile step, about a second per job. Both variables come from the release's `sha256.sum`.

```yaml
name: todo-by
on: [push, pull_request]

jobs:
  todo-by:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7

      - name: Check overdue todo-by tags
        env:
          TODOBY_VERSION: v0.6.0
          TODOBY_SHA256: bd9cd3e526cca970361e52ad4919ce6a585d4bc5c1adc373e09166b0133bd2ba
        run: |
          ASSET="todo-by-cli-x86_64-unknown-linux-musl.tar.xz"
          curl --proto '=https' --tlsv1.2 -sSfL \
            "https://github.com/alies-dev/todo-by/releases/download/${TODOBY_VERSION}/${ASSET}" -o /tmp/todo-by.tar.xz
          echo "${TODOBY_SHA256}  /tmp/todo-by.tar.xz" | sha256sum -c -
          tar -xJf /tmp/todo-by.tar.xz -C /tmp
          /tmp/todo-by-cli-x86_64-unknown-linux-musl/todo-by
```

On a codebase with existing overdue tags, phase it in with `continue-on-error: true`, or `todo-by --warn N --exit-zero` so deadlines surface without failing the build. The release also ships an installer script if you prefer it to the checksum dance.

A reader that stops reading does not change the exit code: `todo-by | head -4` ends the output where `head` stopped and reports on the scan it ran, so `set -o pipefail` still fails a job whose tree has overdue tags.
