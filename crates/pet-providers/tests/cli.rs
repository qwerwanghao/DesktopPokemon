#![cfg(target_os = "linux")]
use pet_platform::mock::MockPlatformAdapter;
use pet_providers::*;
use pet_security::DataClass;
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

fn config(dir: &tempfile::TempDir, body: &str) -> CliConfig {
    let binary = dir.path().join("fake");
    let script = format!(
        r#"#!/bin/sh
test -z "$OPENAI_API_KEY" && test -z "$(ls -A)" || exit 9
case "$1" in
 --version) echo 'fake 2.3.0'; exit;;
 --help) echo 'Usage: exec --model --extensions --no-tools --json --prompt-stdin --prompt --output-format -p --tools --strict-mcp-config --restricted --disallowedTools'; exit;;
 exec) if test "$2" = --help; then echo '--model --ignore-user-config --no-tools --sandbox --ephemeral --skip-git-repo-check --json'; exit; fi;;
esac
{body}
"#
    );
    fs::write(&binary, script).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    toml::from_str(&format!(
        r#"
id="fixture"
protocol="cli_custom"
display_name="自定义"
billing_source="subscription_cli"
binary_path="{}"
args_template=["ask","--no-tools","--json","--prompt-stdin"]
input_mode="stdin_text"
output_mode="json_path"
output_text_path="$.response.text"
output_usage_tokens_path="$.usage.total_tokens"
timeout_ms=5000
max_stdout_bytes=262144
max_stderr_bytes=65536
env_allowlist=["PATH"]
pure_inference_verified=true
"#,
        binary.display()
    ))
    .unwrap()
}
fn provider(c: CliConfig) -> CustomCliProvider {
    CustomCliProvider::new(c, Arc::new(MockPlatformAdapter::default())).unwrap()
}
fn req() -> ChatRequest {
    ChatRequest::new(
        "test",
        vec![ChatMessage::new(
            MessageRole::User,
            "ok sk-private",
            DataClass::NormalMemory,
        )],
    )
}

#[tokio::test]
async fn isolated_text_json_and_argument_modes() {
    if std::env::var_os("OPENAI_API_KEY").is_none() {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "isolated_text_json_and_argument_modes"])
            .env("OPENAI_API_KEY", "fixture")
            .status()
            .unwrap()
            .success());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = provider(config(
        &dir,
        r#"test "$(cat)" = 'ok [REDACTED_SECRET]' || exit 4
echo '{"response":{"text":"done"},"usage":{"total_tokens":9}}'"#,
    ));
    assert!(p.descriptor().capabilities.pure_inference_only);
    p.health_check(CancellationToken::new()).await.unwrap();
    let r = p.complete(req(), CancellationToken::new()).await.unwrap();
    assert_eq!(r.text, "done");
    assert_eq!(r.usage.unwrap().input_tokens, 9);
    let mut c = config(
        &dir,
        r#"cat | grep '"messages"' >/dev/null || exit 2
echo '{"response":{"text":"old"}}'
echo '{"response":{"text":"new"}}'"#,
    );
    c.input_mode = InputMode::StdinJson;
    c.output_mode = OutputMode::JsonlLastEvent;
    assert_eq!(
        provider(c)
            .complete(req(), CancellationToken::new())
            .await
            .unwrap()
            .text,
        "new"
    );
    let mut c = config(&dir, "echo \"$2\"");
    c.input_mode = InputMode::ArgPlaceholder;
    c.args_template = vec!["--no-tools".into(), "{prompt}".into()];
    c.output_mode = OutputMode::StdoutText;
    assert_eq!(
        provider(c)
            .complete(req(), CancellationToken::new())
            .await
            .unwrap()
            .text,
        "ok [REDACTED_SECRET]"
    );
}
#[tokio::test]
async fn verified_builtin_profiles() {
    for (kind, output) in [
        (BuiltinCli::Codex, r#"{"item":{"text":"done"}}"#),
        (BuiltinCli::Claude, r#"{"result":"done"}"#),
        (BuiltinCli::Gemini, r#"{"response":"done"}"#),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let c = config(&dir, &format!("cat >/dev/null; echo '{output}'"));
        let p = CustomCliProvider::builtin(
            kind,
            c.id,
            c.binary_path,
            Arc::new(MockPlatformAdapter::default()),
        );
        assert_eq!(
            p.complete(req(), CancellationToken::new())
                .await
                .unwrap()
                .text,
            "done"
        );
    }
}
#[tokio::test]
async fn refuses_unverified_or_incompatible_and_traps_overflow() {
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&d, "exit 9");
    c.pure_inference_verified = false;
    c.binary_path = d.path().join("nonexistent");
    assert_eq!(
        provider(c).complete(req(), CancellationToken::new()).await,
        Err(ProviderError::Unverified)
    );
    let c = config(&d, "exit 9");
    let s = fs::read_to_string(&c.binary_path)
        .unwrap()
        .replace("--no-tools", "--no-tools-unsafe");
    fs::write(&c.binary_path, s).unwrap();
    let p = provider(c);
    assert_eq!(
        p.health_check(CancellationToken::new()).await,
        Err(ProviderError::IncompatibleVersion)
    );
    assert_eq!(
        p.complete(req(), CancellationToken::new()).await,
        Err(ProviderError::IncompatibleVersion)
    );
    let mut conflict = config(&d, "exit 9");
    conflict.args_template.extend(["--no-tools=false".into()]);
    assert_eq!(
        provider(conflict)
            .health_check(CancellationToken::new())
            .await,
        Err(ProviderError::IncompatibleVersion)
    );
    let c = config(&d, "head -c 262145 /dev/zero; sleep 5");
    assert_eq!(
        provider(c).complete(req(), CancellationToken::new()).await,
        Err(ProviderError::OutputLimit)
    );
}
#[tokio::test]
async fn timeout_and_cancel_reap_cli_descendants() {
    for cancel in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let pid = d.path().join("pids");
        let mut c = config(
            &d,
            &format!("sleep 60 & echo $$ $! > '{}'; wait", pid.display()),
        );
        c.timeout_ms = if cancel { 5000 } else { 800 };
        let token = CancellationToken::new();
        let copy = token.clone();
        let task = tokio::spawn(async move { provider(c).complete(req(), copy).await });
        tokio::time::timeout(Duration::from_secs(2), async {
            while fs::read_to_string(&pid)
                .unwrap_or_default()
                .split_whitespace()
                .count()
                != 2
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        if cancel {
            token.cancel();
        }
        assert_eq!(
            task.await.unwrap(),
            Err(if cancel {
                ProviderError::Cancelled
            } else {
                ProviderError::Timeout
            })
        );
        let pids = fs::read_to_string(pid).unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while pids.split_whitespace().any(|p| {
                fs::read_to_string(format!("/proc/{p}/stat")).is_ok_and(|s| !s.contains(") Z "))
            }) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}
