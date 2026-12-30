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
