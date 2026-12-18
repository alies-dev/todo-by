//! Runs the real binary with `--online` in a checkout whose remote belongs
//! to another tracker, and checks that nothing was handed to a transport.
//!
//! An empty failure list from the resolver cannot prove that: what matters
//! is whether `gh` or `curl` was ever spawned, since gh would be given the
//! environment tokens for the checkout's own remote host. So fake ones go
//! first on PATH and record every call, and git runs with no system or
//! global config, so an `insteadOf` alias cannot reroute the remote.

use std::fs;
use std::path::Path;
use std::process::Command;

/// Split in two so this file does not carry a whole tag: CI scans the
/// repository with the tool itself.
const FIXTURE: &str = concat!(
    "// todo-",
    "by #5 bare reference\n",
    "// todo-",
    "by https://codeberg.org:8443/o/r/issues/5 foreign link\n",
);

/// Strips everything from the environment that could steer git or the
/// output format away from what the test sets up.
fn isolated(cmd: &mut Command, global_config: &Path) {
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy().into_owned();
        if name.starts_with("GIT_") || name.starts_with("TODO_BY_") {
            cmd.env_remove(&name);
        }
    }
    cmd.env_remove("GITHUB_ACTIONS")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", global_config)
        .env("GH_ENTERPRISE_TOKEN", "secret");
}

/// Fake `gh` and `curl` appending their argv to `log`. Shell scripts, so
/// Unix only; elsewhere the run still has to report the finding and exit 1.
#[cfg(unix)]
fn fake_transports(bin: &Path, log: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for name in ["gh", "curl"] {
        let script = bin.join(name);
        let body = format!(
            "#!/bin/sh\necho \"{name} $*\" >> '{}'\nexit 1\n",
            log.display()
        );
        fs::write(&script, body).expect("fake transport");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}

#[cfg(not(unix))]
fn fake_transports(_bin: &Path, _log: &Path) {}

#[test]
fn a_foreign_remote_never_reaches_a_transport() {
    // The second spelling is the same host written fully qualified, which
    // once slipped past an exact comparison and was trusted with tokens.
    // The others are origins GitHub would refuse (a slug outside its
    // charset, a query hiding another host, no path at all): none may be
    // dropped, letting the GitHub upstream answer for `#N`.
    for (name, origin, upstream) in [
        ("plain", "git@gitlab.com:grp/proj.git", None),
        ("fqdn", "git@gitlab.com.:grp/proj.git", None),
        (
            "invalid-slug",
            "https://gitlab.com/team_ops/app.git",
            Some("https://github.com/acme/app.git"),
        ),
        (
            "query",
            "https://gitlab.com?ref=@other.example/team/app.git",
            None,
        ),
        (
            "no-path",
            "https://gitlab.com",
            Some("https://github.com/acme/app.git"),
        ),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "todo-by-foreign-remote-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let (bin, repo) = (dir.join("bin"), dir.join("repo"));
        fs::create_dir_all(&bin).expect("bin dir");
        fs::create_dir_all(&repo).expect("repo dir");
        let (global_config, log) = (dir.join("gitconfig"), dir.join("calls.log"));
        fs::write(&global_config, "").expect("empty git config");
        fake_transports(&bin, &log);
        let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )))
        .expect("PATH");

        let mut setup = vec![vec!["init", "-q"], vec!["remote", "add", "origin", origin]];
        if let Some(upstream) = upstream {
            setup.push(vec!["remote", "add", "upstream", upstream]);
        }
        for args in &setup {
            let mut git = Command::new("git");
            git.args(args).current_dir(&repo);
            isolated(&mut git, &global_config);
            assert!(git.status().expect("run git").success(), "git {args:?}");
        }
        fs::write(repo.join("a.rs"), FIXTURE).expect("fixture");

        let mut todo_by = Command::new(env!("CARGO_BIN_EXE_todo-by"));
        todo_by
            .args(["--online", "--format", "json"])
            .current_dir(&repo)
            .env("PATH", path);
        isolated(&mut todo_by, &global_config);
        let out = todo_by.output().expect("run todo-by");
        let calls = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_dir_all(&dir);

        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {stdout}{stderr}");
        assert_eq!(
            stdout.matches("\"kind\":\"issue-error\"").count(),
            2,
            "{name}: {stdout}"
        );
        assert!(stdout.contains("#N cannot be checked"), "{name}: {stdout}");
        assert!(stdout.contains("Codeberg issues"), "{name}: {stdout}");
        assert!(calls.is_empty(), "{name}: transport called:\n{calls}");
    }
}
