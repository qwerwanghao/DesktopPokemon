use pet_core::{
    InterventionMode::*,
    RiskLevel::{self, *},
};
use pet_security::{PermissionDecision::*, Rung::*, *};
use serde_json::{json, Value};
use std::time::Duration;

fn request(risk: RiskLevel) -> PermissionRequest<'static> {
    let (tool_id, rung) = match risk {
        L0 => ("presence.read", R0),
        L1 => ("rest_overlay", R3),
        L1OptIn => (LOCK_SCREEN, R4),
        L2 => ("file.write", R0),
    };
    PermissionRequest {
        source: PermissionSource::Agent,
        principal: "agent",
        skill_trust: SkillTrustLevel::Untrusted,
        mcp_server_reviewed: false,
        mcp_read_only: None,
        tool_id,
        target_scope: "C:/docs/out",
        args: &Value::Null,
        risk,
        rung,
        mode: Standard,
        custom: CustomPolicy {
            max_rung: R4,
            allow_lock_screen: true,
            allow_minimize: false,
        },
        focus_or_fullscreen_dnd: false,
        now_ms: 10,
    }
}
fn grant(scope_type: GrantScope, pattern: &str, risk: RiskLevel) -> PermissionGrantRecord {
    PermissionGrantRecord {
        id: "g".into(),
        scope_type,
        scope_pattern: pattern.into(),
        risk_level: risk,
        decision: GrantDecision::Allow,
        note: None,
        expires_at_ms: Some(11),
        created_at_ms: 1,
    }
}
#[test]
fn all_modes_risks_focus_and_opt_in() {
    for opted_in in [false, true] {
        let store = InMemoryGrantStore::default();
        if opted_in {
            store
                .save_grant(&grant(GrantScope::LockScreenOptIn, LOCK_SCREEN, L1OptIn))
                .unwrap()
        }
        let gateway = PermissionGateway::new(&store);
        for mode in [Gentle, Standard, Strict, SelfDiscipline, Dnd, Custom] {
            for focus in [false, true] {
                for risk in [L0, L1, L1OptIn, L2] {
                    let req = PermissionRequest {
                        mode,
                        focus_or_fullscreen_dnd: focus,
                        ..request(risk)
                    };
                    let result = gateway.evaluate(&req);
                    let quiet = focus || mode == Dnd;
                    match risk {
                        L0 => assert_eq!(result, Allowed),
                        L1 if quiet => assert!(matches!(
                            result,
                            Downgraded {
                                max_rung: R0,
                                fallback_action: FallbackAction::QuietBadge,
                                ..
                            }
                        )),
                        L1 if mode == Gentle => {
                            assert!(matches!(result, Downgraded { max_rung: R1, .. }))
                        }
                        L1 => assert_eq!(result, Allowed),
                        L1OptIn if !opted_in => assert_eq!(
                            result,
                            Denied {
                                reason: Reason::LockScreenNotOptedIn
                            }
                        ),
                        L1OptIn if quiet => {
                            assert!(matches!(result, Downgraded { max_rung: R0, .. }))
                        }
                        L1OptIn if matches!(mode, Custom | SelfDiscipline) => {
                            assert_eq!(result, ApprovedRule)
                        }
                        L1OptIn => assert!(matches!(result, Denied { .. })),
                        L2 => assert!(matches!(result, RequiresApproval(_))),
                    }
                }
            }
        }
    }
}

#[test]
fn mode_restrictions_and_lock_are_independent() {
    let store = InMemoryGrantStore::default();
    let gateway = PermissionGateway::new(&store);
    let mut req = PermissionRequest {
        mode: Custom,
        ..request(L1OptIn)
    };
    store
        .save_grant(&grant(
            GrantScope::Tool,
            &req.rule_pattern().unwrap(),
            L1OptIn,
        ))
        .unwrap();
    assert!(matches!(gateway.evaluate(&req), Denied { .. }));
    store
        .save_grant(&grant(GrantScope::LockScreenOptIn, LOCK_SCREEN, L1OptIn))
        .unwrap();
    req.custom.allow_lock_screen = false;
    assert!(matches!(gateway.evaluate(&req), Denied { .. }));
    req.mode = SelfDiscipline;
    assert_eq!(gateway.evaluate(&req), ApprovedRule);
    req.now_ms = 11;
    assert!(matches!(gateway.evaluate(&req), Denied { .. }));
    req.risk = L0;
    req.rung = R0;
    assert!(matches!(gateway.evaluate(&req), Denied { .. }));
    for mode in [Gentle, Standard, Strict, SelfDiscipline, Dnd, Custom] {
        let req = PermissionRequest {
            mode,
            tool_id: "minimize_foreground_window",
            ..request(L1)
        };
        assert_eq!(
            gateway.evaluate(&req) == Allowed,
            matches!(mode, Strict | SelfDiscipline)
        );
    }
}

#[test]
fn rule_identity_expiry_deny_and_prompt() {
    let store = InMemoryGrantStore::default();
    let gateway = PermissionGateway::new(&store);
    let args = json!({"secret":"value","payload":"Bearer raw"});
    let mut req = PermissionRequest {
        args: &args,
        ..request(L2)
    };
    let RequiresApproval(prompt) = gateway.evaluate(&req) else {
        panic!()
    };
    assert_eq!(
        prompt.argument_summary,
        json!({"secret":"[REDACTED]","payload":"[REDACTED_SECRET]"})
    );
    assert_eq!(prompt.tool_id, req.tool_id);
    assert_eq!(prompt.source, req.source);
    assert_eq!(prompt.target_scope, req.target_scope);
    assert!(!prompt.risk_explanation.is_empty());
    assert!(store.save_grant(&grant(GrantScope::Tool, "*", L2)).is_err());
    for target_scope in ["", "*", ".", "/", "C:/", "C:/docs/../out"] {
        assert!(PermissionRequest {
            target_scope,
            ..req
        }
        .rule_pattern()
        .is_none());
    }
    let allow = grant(GrantScope::Tool, &req.rule_pattern().unwrap(), L2);
    let deny = PermissionGrantRecord {
        id: "deny".into(),
        decision: GrantDecision::Deny,
        ..allow.clone()
    };
    store.save_grant(&deny).unwrap();
    store.save_grant(&allow).unwrap();
    assert_eq!(
        gateway.evaluate(&req),
        Denied {
            reason: Reason::ExplicitDeny
        }
    );
    assert!(store.revoke_grant("deny").unwrap());
    assert_eq!(gateway.evaluate(&req), ApprovedRule);
    for altered in [
        PermissionRequest {
            target_scope: "C:/docs/out2",
            ..req
        },
        PermissionRequest {
            target_scope: "C:/docs/../out",
            ..req
        },
        PermissionRequest {
            tool_id: "file.delete",
            ..req
        },
        PermissionRequest {
            source: PermissionSource::Scheduler,
            ..req
        },
        PermissionRequest {
            principal: "other",
            ..req
        },
        PermissionRequest { now_ms: 0, ..req },
        PermissionRequest { now_ms: 11, ..req },
    ] {
        assert!(matches!(gateway.evaluate(&altered), RequiresApproval(_)))
    }
    req.now_ms = 10;
    store.save_grant(&deny).unwrap();
    assert_eq!(
        gateway.evaluate(&req),
        Denied {
            reason: Reason::ExplicitDeny
        }
    );
}
#[test]
fn skills_and_mcp_fail_closed() {
    let store = InMemoryGrantStore::default();
    let gateway = PermissionGateway::new(&store);
    for risk in [L0, L1, L1OptIn, L2] {
        let req = PermissionRequest {
            source: PermissionSource::Skill,
            ..request(risk)
        };
        assert_eq!(
            gateway.evaluate(&req),
            Denied {
                reason: Reason::SkillUntrusted
            }
        );
    }
    let mut req = PermissionRequest {
        source: PermissionSource::Skill,
        skill_trust: SkillTrustLevel::Reviewed,
        ..request(L2)
    };
    store
        .save_grant(&grant(GrantScope::Tool, &req.rule_pattern().unwrap(), L2))
        .unwrap();
    assert!(matches!(gateway.evaluate(&req), RequiresApproval(_)));
    req.skill_trust = SkillTrustLevel::Trusted;
    assert_eq!(gateway.evaluate(&req), ApprovedRule);
    for hint in [None, Some(false), Some(true)] {
        for reviewed in [false, true] {
            let req = PermissionRequest {
                source: PermissionSource::Mcp,
                mcp_read_only: hint,
                mcp_server_reviewed: reviewed,
                ..request(L0)
            };
            assert_eq!(
                mcp_tool_default_risk(hint, reviewed),
                if reviewed && hint == Some(true) {
                    L0
                } else {
                    L2
                }
            );
            let result = gateway.evaluate(&req);
            if !reviewed {
                assert_eq!(
                    result,
                    Denied {
                        reason: Reason::UnreviewedServer
                    }
                )
            } else if hint == Some(true) {
                assert_eq!(result, Allowed)
            } else {
                assert!(matches!(result, RequiresApproval(_)))
            }
        }
    }
}

#[test]
fn failure_never_escalates() {
    use Reason::*;
    for rung in [R0, R1, R2, R3, R4] {
        for reason in [
            PrivilegeInsufficientUipi,
            LockScreenNotOptedIn,
            L2Denied,
            SkillUntrusted,
        ] {
            match downgrade_on_failure(rung, reason) {
                Downgraded { max_rung, .. } => {
                    assert!(max_rung < rung && max_rung <= R2);
                    assert!(!matches!(reason, L2Denied | SkillUntrusted));
                }
                Denied { .. } => assert!(rung == R0 || matches!(reason, L2Denied | SkillUntrusted)),
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}
#[test]
fn inference_only_cli() -> std::io::Result<()> {
    #[cfg(windows)]
    let dir = {
        let root = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join(r"DesktopPokemonPet\sandbox\cli-empty");
        std::fs::create_dir_all(&root)?;
        tempfile::tempdir_in(root)?
    };
    #[cfg(not(windows))]
    let dir = tempfile::tempdir()?;
    let policy = CliIsolationPolicy {
        pure_inference_only: true,
        native_tools_disabled: true,
        kill_tree_on_close: true,
        sandbox_cwd: dir.path(),
        env_cleared: true,
        env_keys: &["PATH", "SystemRoot"],
        timeout: Duration::from_secs(60),
        stdout_limit: 256 * 1024,
        stderr_limit: 64 * 1024,
    };
    assert!(policy.validate().is_ok());
    let missing = dir.path().join("missing");
    for bad in [
        CliIsolationPolicy {
            pure_inference_only: false,
            ..policy
        },
        CliIsolationPolicy {
            native_tools_disabled: false,
            ..policy
        },
        CliIsolationPolicy {
            kill_tree_on_close: false,
            ..policy
        },
        CliIsolationPolicy {
            env_cleared: false,
            ..policy
        },
        CliIsolationPolicy {
            sandbox_cwd: &missing,
            ..policy
        },
        CliIsolationPolicy {
            env_keys: &["PATH", "APP_API_KEY"],
            ..policy
        },
        CliIsolationPolicy {
            env_keys: &["pet_db_path"],
            ..policy
        },
        CliIsolationPolicy {
            timeout: Duration::from_secs(61),
            ..policy
        },
        CliIsolationPolicy {
            stdout_limit: 256 * 1024 + 1,
            ..policy
        },
        CliIsolationPolicy {
            stderr_limit: 64 * 1024 + 1,
            ..policy
        },
    ] {
        assert!(bad.validate().is_err())
    }
    std::fs::write(dir.path().join("file"), "text")?;
    assert!(policy.validate().is_err());
    Ok(())
}

#[test]
fn private_target_scope_matches_without_persisting_usernames() {
    let store = InMemoryGrantStore::default();
    let req = PermissionRequest {
        target_scope: r"C:\Users\PrivateName\notes.txt",
        ..request(L2)
    };
    let pattern = req.rule_pattern().unwrap();
    assert!(!pattern.contains("PrivateName"));
    store
        .save_grant(&grant(GrantScope::Tool, &pattern, L2))
        .unwrap();
    let gateway = PermissionGateway::new(&store);
    assert_eq!(gateway.evaluate(&req), ApprovedRule);
    let other = PermissionRequest {
        target_scope: r"C:\Users\OtherName\notes.txt",
        ..req
    };
    assert!(matches!(gateway.evaluate(&other), RequiresApproval(_)));
}
