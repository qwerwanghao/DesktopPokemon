#![cfg(target_os = "linux")]
use pet_platform::{mock::MockPlatformAdapter, *};
use std::{fs, time::Duration};
use tokio_util::sync::CancellationToken;

fn shell(script: &str) -> SandboxedProcessSpec {
    SandboxedProcessSpec::new("/bin/sh", vec!["-c".into(), script.into()])
}

#[tokio::test]
async fn clean_environment_and_empty_disposable_cwd() {
    // Set a synthetic secret in an isolated copy of the test runner, never mutate
    // the environment of a multithreaded test process.
    if std::env::var_os("M1_SECRET_FIXTURE").is_none() {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "clean_environment_and_empty_disposable_cwd"])
            .env("M1_SECRET_FIXTURE", "private")
            .status()
            .unwrap()
            .success());
        return;
    }
    let out = MockPlatformAdapter::default()
        .run_sandboxed_command(
            shell(
                r#"test -z "$M1_SECRET_FIXTURE" && test -n "$PATH" && test -z "$(ls -A)" || exit 9
        pwd
        echo log >&2
        exit 7"#,
            ),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out.exit_code, Some(7));
    assert_eq!(out.stderr, b"log\n");
    let dir = String::from_utf8(out.stdout).unwrap();
    assert!(!std::path::Path::new(dir.trim()).exists());
}

#[tokio::test]
async fn rejects_each_stream_on_overflow_before_timeout() {
    for (name, script) in [
        ("stdout", "printf 12345; sleep 10"),
        ("stderr", "printf 12345 >&2; sleep 10"),
    ] {
        let mut spec = shell(script);
        spec.stdout_limit = 4;
        spec.stderr_limit = 4;
        spec.timeout = Duration::from_secs(2);
        assert_eq!(
            MockPlatformAdapter::default()
                .run_sandboxed_command(spec, CancellationToken::new())
                .await
                .unwrap_err(),
            PlatformError::OsFailure(format!("{name} limit exceeded"))
        );
    }
}

async fn kill_tree(cancel: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pids");
    let mut spec = shell(r#"sleep 60 & echo $$ $! > "$1"; wait"#);
    spec.args
        .extend(["fixture".into(), path.to_str().unwrap().into()]);
    spec.timeout = Duration::from_millis(if cancel { 5000 } else { 800 });
    let token = CancellationToken::new();
    let child_token = token.clone();
    let task = tokio::spawn(async move {
        MockPlatformAdapter::default()
            .run_sandboxed_command(spec, child_token)
            .await
    });
    let pids = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(s) = fs::read_to_string(&path) {
                let ids: Vec<_> = s
                    .split_whitespace()
                    .map(|s| s.parse::<u32>().unwrap())
                    .collect();
                if ids.len() == 2 {
                    break ids;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let alive = |pid: &u32| {
        fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
    };
    assert!(pids.iter().all(alive));
    if cancel {
        token.cancel();
    }
    let expected = if cancel { "cancelled" } else { "timeout" };
    assert_eq!(
        task.await.unwrap().unwrap_err(),
        PlatformError::OsFailure(expected.into())
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        while pids.iter().any(alive) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("shell or grandchild survived");
}

#[tokio::test]
async fn cancellation_kills_descendants() {
    kill_tree(true).await;
}
#[tokio::test]
async fn timeout_kills_descendants() {
    kill_tree(false).await;
}

#[tokio::test]
async fn stdin_eof_environment_and_directory_policy() {
    let platform = MockPlatformAdapter::default();
    let dir = tempfile::tempdir().unwrap();
    let mut spec = shell("pwd; /usr/bin/env; /bin/cat");
    spec.working_dir = Some(dir.path().into());
    spec.env_allowlist = Some(vec![]);
    spec.stdin = Some(vec![b'x'; 150000]);
    let out = platform
        .run_sandboxed_command(spec, CancellationToken::new())
        .await
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with(dir.path().to_str().unwrap()));
    assert!(!text.contains("PATH="));
    assert!(text.ends_with(&"x".repeat(150000)));
    let link_dir = tempfile::tempdir().unwrap();
    let link = link_dir.path().join("sandbox-link");
    std::os::unix::fs::symlink(dir.path(), &link).unwrap();
    let mut spec = shell("exit 0");
    spec.working_dir = Some(link);
    assert!(platform.spawn_sandboxed_stdio(spec).is_err());
    let mut spec = shell("exit 0");
    spec.stdin = Some(vec![0; 1024 * 1024 + 1]);
    assert!(platform
        .run_sandboxed_command(spec, CancellationToken::new())
        .await
        .is_err());
    std::fs::write(dir.path().join("file"), b"").unwrap();
    for path in [
        ".".into(),
        dir.path().to_owned(),
        dir.path().join("missing"),
    ] {
        let mut spec = shell("exit 0");
        spec.working_dir = Some(path);
        assert!(platform.spawn_sandboxed_stdio(spec).is_err());
    }
    let mut spec = shell("exit 0");
    spec.env_allowlist = Some(vec!["OPENAI_API_KEY".into()]);
    assert!(platform.spawn_sandboxed_stdio(spec).is_err());
}
#[tokio::test]
async fn interactive_drop_kills_tree() {
    let mut session = MockPlatformAdapter::default()
        .spawn_sandboxed_stdio(shell("sleep 60 & read msg; echo $msg $$ $!; wait"))
        .unwrap();
    session.write_line(b"hello".to_vec()).await.unwrap();
    let reply = String::from_utf8(session.read_line(100).await.unwrap()).unwrap();
    assert!(reply.starts_with("hello "));
    drop(session);
    tokio::time::timeout(Duration::from_secs(2), async {
        while reply.split_whitespace().skip(1).any(|pid| {
            fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
