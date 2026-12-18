//! `--all` end to end: which tags come back as records, what the summary
//! says about them, and that they never move the exit code.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Tags split in two so this file carries none: CI scans the repository
/// with the tool itself, and the version and issue tags would otherwise
/// pull `git describe` and the offline note into that run.
const PENDING: &str = concat!(
    "// todo-",
    "by 2998-01: plan the migration\n",
    "// todo-",
    "by >=v9.0: drop the shim\n",
    "// todo-",
    "by #12: close with the issue\n",
);
const OVERDUE: &str = concat!("// todo-", "by 2000-01-01: expired\n");

fn tree(name: &str, contents: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("todo-by-all-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    fs::write(dir.join("a.rs"), contents).expect("fixture file");
    // Config discovery stops at the first todo-by.toml, so an empty one
    // keeps an ancestor's (a version-cmd, say) out of the run.
    fs::write(dir.join("todo-by.toml"), "").expect("fixture config");
    dir
}

/// Pinned to its arguments, like `closed_reader.rs`: `GITHUB_ACTIONS`
/// alone would switch the format, and the cwd decides which config loads.
fn run(args: &[&str], dir: &Path, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_todo-by"));
    cmd.args(["--today", "2998-01-01", "--offline", "--color", "never"])
        .args(args)
        .arg(dir)
        .current_dir(dir)
        .env_remove("GITHUB_ACTIONS")
        .env_remove("TODO_BY_FORMAT")
        .env_remove("TODO_BY_WARN")
        .env_remove("TODO_BY_VERSION")
        .envs(env.iter().copied());
    cmd.output().expect("run todo-by")
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("utf-8 stdout")
}

fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).expect("utf-8 stderr")
}

#[test]
fn json_lists_every_pending_tag_and_exits_zero() {
    let dir = tree("json", PENDING);
    let path = dir.join("a.rs").display().to_string().replace('\\', "\\\\");
    let out = run(
        &["--all", "--format", "json", "--current-version", "1.0"],
        &dir,
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "{{\"type\":\"tag\",\"kind\":\"date\",\"status\":\"pending\",\"path\":\"{path}\",\"line\":1,\"date\":\"2998-01\",\"deadline\":\"2998-01-31\",\"days_until_due\":30,\"message\":\"plan the migration\",\"trigger\":\"2998-01\",\"text\":\"pending until 2998-01-31 (in 30 days): plan the migration\"}}\n\
             {{\"type\":\"tag\",\"kind\":\"version\",\"status\":\"pending\",\"path\":\"{path}\",\"line\":2,\"constraint\":\">=v9.0\",\"current_version\":\"1.0\",\"message\":\"drop the shim\",\"trigger\":\">=v9.0\",\"text\":\"pending until >=v9.0 (current 1.0): drop the shim\"}}\n\
             {{\"type\":\"tag\",\"kind\":\"issue\",\"status\":\"unchecked\",\"path\":\"{path}\",\"line\":3,\"reference\":\"#12\",\"message\":\"close with the issue\",\"trigger\":\"#12\",\"text\":\"#12 not checked: close with the issue\"}}\n\
             {{\"type\":\"summary\",\"findings\":0,\"warnings\":0,\"tags\":3}}\n"
        )
    );
    // --all does not imply --online: the note still says so.
    assert!(
        stderr(&out).contains("1 issue tag not checked"),
        "{}",
        stderr(&out)
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_all_the_same_tree_reports_nothing() {
    let dir = tree("none", PENDING);
    let out = run(&["--format", "json", "--current-version", "1.0"], &dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "{\"type\":\"summary\",\"findings\":0,\"warnings\":0}\n"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn text_interleaves_tags_with_findings_and_counts_both() {
    let dir = tree("text", &format!("{OVERDUE}{PENDING}"));
    let path = dir.join("a.rs").display().to_string();
    let out = run(&["--all", "--current-version", "1.0"], &dir, &[]);
    // The overdue tag alone decides the exit code.
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "{path}:1: overdue since 2000-01-01: expired\n\
             {path}:2: pending until 2998-01-31 (in 30 days): plan the migration\n\
             {path}:3: pending until >=v9.0 (current 1.0): drop the shim\n\
             {path}:4: #12 not checked: close with the issue\n"
        )
    );
    assert!(
        stderr(&out).ends_with("1 finding, 3 tags\n"),
        "{}",
        stderr(&out)
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_unknown_current_version_keeps_its_tags_unchecked_and_still_fails() {
    let dir = tree("unchecked", PENDING);
    // An unparseable version takes the same path as a missing one without
    // asking git, which would answer from any repository enclosing the
    // temp dir. Exit 2 as without --all, but the tag is listed, not dropped.
    let out = run(
        &[
            "--all",
            "--format",
            "json",
            "--current-version",
            "not-a-version",
        ],
        &dir,
        &[],
    );
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let records = stdout(&out);
    assert!(
        records.contains("\"kind\":\"version\",\"status\":\"unchecked\",\"path\":")
            && records.contains("\"current_version\":null,"),
        "{records}"
    );
    assert!(records.ends_with("\"tags\":3}\n"), "{records}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn all_is_a_usage_error_with_the_github_format() {
    let dir = tree("github", PENDING);
    for (args, env) in [
        (&["--all", "--format", "github"][..], &[][..]),
        // Auto-selected in Actions counts too: the user never asked for
        // it, so the error has to say where it came from.
        (&["--all"][..], &[("GITHUB_ACTIONS", "true")][..]),
    ] {
        let out = run(args, &dir, env);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(
            stderr(&out).contains("--all is not supported with the github format"),
            "{}",
            stderr(&out)
        );
    }
    let out = run(&["--all"], &dir, &[("GITHUB_ACTIONS", "true")]);
    assert!(
        stderr(&out).contains("(auto-selected in GitHub Actions)"),
        "{}",
        stderr(&out)
    );
    fs::remove_dir_all(&dir).unwrap();
}
