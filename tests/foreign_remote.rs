//! Runs the real binary with `--online` in a checkout with a remote on
//! another tracker, and checks what was handed to a transport.
//!
//! An empty failure list from the resolver cannot prove that nothing was
//! sent: what matters is whether `gh` or `curl` was ever spawned, and with
//! which credentials, since gh is given the environment tokens for a host
//! this checkout trusts. So fake ones go first on PATH and record every
//! call, and git runs with no system or global config, so an `insteadOf`
//! alias cannot reroute a remote.
//!
//! Unix only: the fakes are shell scripts, and without them a run that
//! does reach a transport would call the real gh.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Where the fakes append their calls. Outside the `TODO_BY_` prefix, which
/// [`isolated`] strips.
const LOG_VAR: &str = "FAKE_TRANSPORT_LOG";

/// A bare reference and a foreign link, split in two so this file does not
/// carry a whole tag: CI scans the repository with the tool itself.
const FIXTURE: &str = concat!(
    "// todo-",
    "by #5 bare reference\n",
    "// todo-",
    "by https://codeberg.org:8443/o/r/issues/5 foreign link\n",
);

/// Removes the test's directory however the test ends, panics included.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", global_config)
        .env("GH_ENTERPRISE_TOKEN", "secret");
}

/// Fake `gh` and `curl`, each appending one line per call: its name,
/// whether it was handed the enterprise token, and its arguments.
fn fake_transports(bin: &Path) {
    for name in ["gh", "curl"] {
        let script = bin.join(name);
        let body = format!(
            "#!/bin/sh\necho \"{name} token=${{GH_ENTERPRISE_TOKEN:+set}} $*\" >> \"${LOG_VAR}\"\nexit 1\n"
        );
        fs::write(&script, body).expect("fake transport");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}

/// The GraphQL requests the fakes recorded: exactly one is expected.
fn the_request(calls: &str) -> &str {
    let requests: Vec<&str> = calls.lines().filter(|l| l.contains("graphql")).collect();
    assert_eq!(requests.len(), 1, "{calls}");
    requests[0]
}

/// A checkout with the given remotes and `fixture`, and an environment
/// whose PATH finds the fakes first.
struct Checkout {
    _dir: TempDir,
    repo: PathBuf,
    global_config: PathBuf,
    log: PathBuf,
    path: std::ffi::OsString,
}

impl Checkout {
    fn new(name: &str, remotes: &[(&str, &str)], fixture: &str) -> Checkout {
        let dir = std::env::temp_dir().join(format!(
            "todo-by-foreign-remote-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let guard = TempDir(dir.clone());
        let (bin, repo) = (dir.join("bin"), dir.join("repo"));
        fs::create_dir_all(&bin).expect("bin dir");
        fs::create_dir_all(&repo).expect("repo dir");
        let (global_config, log) = (dir.join("gitconfig"), dir.join("calls.log"));
        fs::write(&global_config, "").expect("empty git config");
        fake_transports(&bin);
        let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )))
        .expect("PATH");

        let mut setup = vec![vec!["init", "-q"]];
        setup.extend(
            remotes
                .iter()
                .map(|(remote, url)| vec!["remote", "add", remote, url]),
        );
        for args in &setup {
            let mut git = Command::new("git");
            git.args(args).current_dir(&repo);
            isolated(&mut git, &global_config);
            assert!(git.status().expect("run git").success(), "git {args:?}");
        }
        fs::write(repo.join("a.rs"), fixture).expect("fixture");
        let checkout = Checkout {
            _dir: guard,
            repo,
            global_config,
            log,
            path,
        };
        checkout.prove_the_spy_works();
        checkout
    }

    /// Calls both fakes through the PATH the real run gets, so an empty log
    /// afterwards means nothing was called rather than that a real gh
    /// shadowed the fake or the log could not be written.
    fn prove_the_spy_works(&self) {
        for name in ["gh", "curl"] {
            let mut cmd = Command::new(name);
            cmd.arg("--probe")
                .env("PATH", &self.path)
                .env(LOG_VAR, &self.log);
            isolated(&mut cmd, &self.global_config);
            cmd.output().expect("run the fake transport");
        }
        let calls = fs::read_to_string(&self.log).expect("the fakes write the log");
        assert_eq!(calls, "gh token=set --probe\ncurl token=set --probe\n");
        fs::write(&self.log, "").expect("truncate the log");
    }

    /// Runs `todo-by --online` and returns its output and every call the
    /// fakes recorded.
    fn run(&self) -> (Output, String) {
        let mut todo_by = Command::new(env!("CARGO_BIN_EXE_todo-by"));
        todo_by
            .args(["--online", "--format", "json"])
            .current_dir(&self.repo)
            .env("PATH", &self.path)
            .env(LOG_VAR, &self.log);
        isolated(&mut todo_by, &self.global_config);
        let out = todo_by.output().expect("run todo-by");
        let calls = fs::read_to_string(&self.log).expect("read the log");
        (out, calls)
    }
}

#[test]
fn a_foreign_remote_never_reaches_a_transport() {
    // The second spelling is the same host written fully qualified, which
    // once slipped past an exact comparison and was trusted with tokens.
    // The others are origins GitHub would refuse (a slug outside its
    // charset, a query hiding another host, no path at all) or an scp-like
    // remote whose path starts with `//`: none may be dropped or misread,
    // letting the GitHub upstream or another host answer for `#N`.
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
        (
            "scp-double-slash",
            "git@gitlab.com://mirror.example/team/app.git",
            None,
        ),
    ] {
        let mut remotes = vec![("origin", origin)];
        remotes.extend(upstream.map(|url| ("upstream", url)));
        let (out, calls) = Checkout::new(name, &remotes, FIXTURE).run();

        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {stdout}{stderr}");
        assert_eq!(
            stdout.matches("\"kind\":\"issue-error\"").count(),
            2,
            "{name}: {stdout}"
        );
        assert!(stdout.contains("#N cannot be checked"), "{name}: {stdout}");
        // `repo` names github.com only, so it is offered only for that.
        assert!(
            stdout.contains("or, for a github.com repository, set repo"),
            "{name}: {stdout}"
        );
        assert!(stdout.contains("Codeberg issues"), "{name}: {stdout}");
        assert!(calls.is_empty(), "{name}: transport called:\n{calls}");
    }
}

#[test]
fn remotes_on_two_enterprise_hosts_trust_neither() {
    // An enterprise token belongs to one instance, and nothing says which
    // of the two it is. The hosts disagree whatever the paths say, so an
    // origin GitHub's slug rules would refuse still counts.
    let fixture = concat!(
        "// todo-",
        "by https://ghe-b.example/team/app/issues/5 the other host\n",
    );
    for (name, origin) in [
        ("two-hosts", "https://ghe-a.corp/team/app.git"),
        (
            "two-hosts-invalid-slug",
            "https://ghe-a.corp/team_ops/app.git",
        ),
    ] {
        let checkout = Checkout::new(
            name,
            &[
                ("origin", origin),
                ("upstream", "https://ghe-b.example/team/app.git"),
            ],
            fixture,
        );
        let (_, calls) = checkout.run();
        let request = the_request(&calls);
        assert!(
            request.starts_with("gh token= ") && request.contains("--hostname ghe-b.example"),
            "{name}: {calls}"
        );
    }
}

#[test]
fn a_hostless_remote_does_not_cost_the_other_its_trust() {
    // A `file://` mirror names no host, so it cannot disagree with one.
    let fixture = concat!(
        "// todo-",
        "by https://ghe.example/team/app/issues/5 own host\n",
    );
    for (name, origin, upstream) in [
        (
            "file-upstream",
            "https://ghe.example/team/app.git",
            "file:///tmp/mirror.git",
        ),
        (
            "file-origin",
            "file:///tmp/mirror.git",
            "https://ghe.example/team/app.git",
        ),
    ] {
        let checkout = Checkout::new(name, &[("origin", origin), ("upstream", upstream)], fixture);
        let (_, calls) = checkout.run();
        let request = the_request(&calls);
        assert!(
            request.starts_with("gh token=set ") && request.contains("--hostname ghe.example"),
            "{name}: {calls}"
        );
    }
}

#[test]
fn a_remote_host_that_cannot_be_read_withholds_all_remote_trust() {
    // Fail closed: a host this tool cannot represent might be the very one
    // the other remote names, or a different one.
    let fixture = concat!(
        "// todo-",
        "by https://ghe.example/team/app/issues/5 own host\n",
    );
    for (name, origin) in [
        ("ipv6-url", "ssh://git@[::1]:2222/team/app.git"),
        ("ipv6-scp", "[::1]:team/app.git"),
    ] {
        let checkout = Checkout::new(
            name,
            &[
                ("origin", origin),
                ("upstream", "https://ghe.example/team/app.git"),
            ],
            fixture,
        );
        let (_, calls) = checkout.run();
        let request = the_request(&calls);
        assert!(
            request.starts_with("gh token= ") && request.contains("--hostname ghe.example"),
            "{name}: {calls}"
        );
    }
}

#[test]
fn a_local_path_is_never_a_trusted_host() {
    // A local path with a colon in it names no host to disagree with.
    let fixture = concat!(
        "// todo-",
        "by https://ghe.example/team/app/issues/5 own host\n",
    );
    let checkout = Checkout::new(
        "path-with-colon",
        &[
            ("origin", "https://ghe.example/team/app.git"),
            ("upstream", "/srv/git:mirror/app.git"),
        ],
        fixture,
    );
    let (_, calls) = checkout.run();
    let request = the_request(&calls);
    assert!(
        request.starts_with("gh token=set ") && request.contains("--hostname ghe.example"),
        "{calls}"
    );
}

#[test]
fn a_foreign_upstream_does_not_cost_the_origin_its_trust() {
    // The foreign upstream rules out bare `#N`, but the origin's host is
    // still this checkout's own, so a link to it keeps the token.
    let fixture = concat!(
        "// todo-",
        "by #5 bare reference\n",
        "// todo-",
        "by https://ghe.example/team/app/issues/5 own host\n",
    );
    let checkout = Checkout::new(
        "trust",
        &[
            ("origin", "https://ghe.example/team/app.git"),
            ("upstream", "https://gitlab.com/team_ops/app.git"),
        ],
        fixture,
    );
    let (out, calls) = checkout.run();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("#N cannot be checked"), "{stdout}");
    let request = the_request(&calls);
    assert!(
        request.starts_with("gh token=set ") && request.contains("--hostname ghe.example"),
        "{calls}"
    );
}
