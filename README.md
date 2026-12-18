<p align="center">
  <img src="https://raw.githubusercontent.com/alies-dev/todo-by/main/assets/banner.svg" alt="todo-by" width="620">
</p>

<p align="center">
  <a href="https://github.com/alies-dev/todo-by/actions/workflows/ci.yml"><img src="https://github.com/alies-dev/todo-by/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/todo-by-cli"><img src="https://img.shields.io/crates/v/todo-by-cli.svg" alt="crates.io"></a>
  <a href="LICENSE"><img src="https://img.shields.io/crates/l/todo-by-cli.svg" alt="license"></a>
</p>

**Fail CI when a TODO comes due.**

Write a TODO with a trigger. `todo-by` stays quiet until the trigger fires, then fails the build. Works in any language and any comment style.

```ts
// @todo-by 2026-12-01 delete the new_checkout flag
// @todo-by 2026-10 drop the Python 3.10 compat shim
// @todo-by v3.0 remove the deprecated getUser()
// @todo-by >v2.0 remove the 1.x config migration
// @todo-by #482 re-enable the flaky upload test
// @todo-by https://github.com/acme/http/issues/45 remove the retry workaround
// @todo-by https://github.com/acme/http/pull/88 drop the vendored patch
```

Once a trigger fires:

```console
$ todo-by --online
./src/checkout.ts:14: overdue since 2026-12-01: delete the new_checkout flag
./src/users.ts:3: version 3.0 reached (v3.0): remove the deprecated getUser()
./tests/upload.test.ts:8: #482 is closed (https://github.com/acme/app/issues/482): re-enable the flaky upload test
3 findings
```

Use it for small, mechanical chores (delete, revert, re-enable) that wait on a date, a release, or an issue. Work that needs an owner or a discussion belongs in your issue tracker.

## Tag syntax

All three lines below are the same tag:

```ts
// @todo-by 2026-12-01 delete the new_checkout flag
// TODO-BY: 2026-12-01 - delete the new_checkout flag
/* todo-by 2026-12-01 delete the new_checkout flag */
```

- The `@` is optional, and the tag is case-insensitive.
- A colon may follow the tag, and one separator (`-`, `:`, `.`, `,`, `;`, `)`) may follow the trigger.
- Trailing comment closers (`*/`, `-->`, `#}`, `}}`) are dropped from the message.
- Every trigger on a line is reported, not just the first.

## Install

```console
brew tap alies-dev/todo-by https://github.com/alies-dev/todo-by
brew install alies-dev/todo-by/todo-by
```

Or `cargo install todo-by-cli --locked`, or a prebuilt binary from [Releases](https://github.com/alies-dev/todo-by/releases). Details in [docs/install.md](https://github.com/alies-dev/todo-by/blob/main/docs/install.md).

## Run

```console
todo-by              # scan the current directory, exit 1 if anything is due
todo-by --warn 14    # also warn about dates due within 14 days
todo-by --online     # also check issue and pull request triggers against GitHub
```

In CI, run the same command; it prints GitHub annotations inside Actions. A ready workflow is in [docs/ci.md](https://github.com/alies-dev/todo-by/blob/main/docs/ci.md).

## Docs

- [Date triggers](https://github.com/alies-dev/todo-by/blob/main/docs/dates.md): accepted formats and early warnings
- [Version triggers](https://github.com/alies-dev/todo-by/blob/main/docs/versions.md): constraints and where the current version comes from
- [Issue and pull request triggers](https://github.com/alies-dev/todo-by/blob/main/docs/issues.md): tokens, private repositories, failures
- [Usage](https://github.com/alies-dev/todo-by/blob/main/docs/usage.md): every flag, output formats, exit codes
- [Configuration](https://github.com/alies-dev/todo-by/blob/main/docs/configuration.md): `todo-by.toml` and environment variables
- [What gets scanned](https://github.com/alies-dev/todo-by/blob/main/docs/scanning.md): ignore rules, dotfiles, binaries
- [CI](https://github.com/alies-dev/todo-by/blob/main/docs/ci.md): GitHub Actions workflow and phasing it in
- [Pipes](https://github.com/alies-dev/todo-by/blob/main/docs/pipes.md): reviewdog, scheduled issues, release checks, pre-commit
- [Install](https://github.com/alies-dev/todo-by/blob/main/docs/install.md): Homebrew, Cargo, binaries, minimum Rust version

## Prior art

Inspired by [phpstan/phpstan-todo-by](https://github.com/staabm/phpstan-todo-by) by Markus Staab.

## License

MIT.
