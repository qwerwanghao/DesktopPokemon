use pet_security::*;
use serde_json::json;

#[test]
fn redact_text_and_json() {
    let r = Redactor::default();
    for secret in [
        "sk-foo_2",
        "AIza123",
        "ghp_x",
        "xoxb-foo",
        "AKIA9",
        "Bearer x.y-z==",
    ] {
        assert_eq!(r.redact(secret), "[REDACTED_SECRET]");
        assert!(validate_export_bundle_clean(secret).is_err());
    }
    let url = "https://a?key=v&token=v&password=v&secret=v&api_key=v#end";
    let clean="https://a?key=[REDACTED]&token=[REDACTED]&password=[REDACTED]&secret=[REDACTED]&api_key=[REDACTED]#end";
    assert_eq!(r.redact(url), clean);
    assert!(validate_export_bundle_clean(url).is_err());
    assert!(validate_export_bundle_clean(clean).is_ok());
    assert_eq!(r.redact(r"C:\Users\名字 A\file"), r"C:\Users\<USER>\file");
    let contact = "user@example.com +1 (212) 555-1234 13812345678";
    assert_eq!(r.redact(contact), contact);
    assert_eq!(
        Redactor::diagnostic().redact(contact),
        "[REDACTED_EMAIL] [REDACTED_PHONE] [REDACTED_PHONE]"
    );
    for key in [
        "Authorization",
        "key",
        "API_KEY",
        "token",
        "password",
        "secret",
        "access_token",
    ] {
        let value = json!([{"nested":[{key:"opaque"}],"sk-abc":"Bearer visible"}]);
        let sanitized = r.redact_json(&value);
        assert_eq!(
            sanitized,
            json!([{"nested":[{key:"[REDACTED]"}],"[REDACTED_SECRET]":"[REDACTED_SECRET]"}])
        );
        assert!(validate_export_bundle_clean(&value.to_string()).is_err());
        assert!(validate_export_bundle_clean(&sanitized.to_string()).is_ok());
    }
    assert!(validate_export_bundle_clean(
        r#"{"name":"x"}
{"\u0074oken":"opaque"}"#
    )
    .is_err());
    assert!(validate_export_bundle_clean(r#"{"field":"\u0073k-secret"}"#).is_err());
}
#[test]
fn llm_privacy_matrix() {
    use DataClass::*;
    for local in [false, true] {
        for class in [
            PresenceSummary,
            NormalMemory,
            LocalOnlyMemory,
            RestrictedMemory,
            Secrets,
            RawLogs,
            CameraOrWindowTitle,
            PttAudioBuffer,
        ] {
            assert_eq!(
                PrivacyGovernance::can_send_to_remote(class, local)
                    == PrivacyDecision::AllowAfterRedaction,
                matches!(class, PresenceSummary | NormalMemory)
                    || local && class == LocalOnlyMemory
            );
        }
    }
}
#[test]
fn retention_and_confirmed_wipe() {
    use WipeStep::*;
    for days in [30, 90, 180, 365] {
        assert!(RetentionPolicy::new(days, days, days).is_ok())
    }
    for days in [0, 29, 31, 366, u16::MAX] {
        assert!(RetentionPolicy::new(90, days, 180).is_err())
    }
    assert_eq!(
        RetentionPolicy::default(),
        RetentionPolicy::new(90, 90, 180).unwrap()
    );
    assert!(FactoryWipePlan::confirmed("delete", true, true).is_err());
    let mut steps = vec![
        StopTasks,
        Delete("data/memory.db*"),
        Delete("backups/"),
        Delete("logs/"),
        Delete("diagnostics/"),
        Delete("config/"),
        PurgeAppSecrets,
    ];
    for (pets, skills) in [(false, false), (true, false), (true, true)] {
        steps.push(RestartSetup);
        assert_eq!(
            FactoryWipePlan::confirmed("DELETE", pets, skills)
                .unwrap()
                .steps(),
            steps
        );
        steps.pop();
        steps.push(if pets {
            Delete("skills/")
        } else {
            Delete("packs/pets/")
        });
    }
}

#[test]
fn redact_quoted_credentials_in_free_text() {
    for line in [
        r#"header {"password":"opaque"}"#,
        r#"api_key = "opaque""#,
        "token='opaque'",
    ] {
        assert!(!Redactor::default().redact(line).contains("opaque"));
        assert!(validate_export_bundle_clean(line).is_err());
    }
}

#[test]
fn diagnostic_redactor_strips_user_paths_and_contacts() {
    let diag = Redactor::diagnostic();
    let raw = r"failed at C:\Users\alice\AppData\Local\x and /home/alice/logs/a.log and /Users/alice/x mail=alice@example.com tel=13812345678 key=sk-secret999";
    let clean = diag.redact(raw);
    for forbidden in [
        "Users",
        "/home/",
        "alice",
        "example.com",
        "13812345678",
        "sk-secret999",
    ] {
        assert!(!clean.contains(forbidden), "{forbidden} leaked in {clean}");
    }
    assert!(clean.contains("<USER_DIR>"));
    assert!(validate_diagnostic_bundle_clean(&clean).is_ok());
    assert!(validate_diagnostic_bundle_clean(raw).is_err());
    assert!(validate_diagnostic_bundle_clean(r"prefix C:\Users\bob\file").is_err());
    assert!(validate_diagnostic_bundle_clean("prefix /home/bob/file").is_err());
    assert!(validate_diagnostic_bundle_clean("prefix alice@example.com").is_err());
}
