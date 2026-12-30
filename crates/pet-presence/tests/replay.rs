use pet_core::{PresenceState::*, VerificationClass::*};
use pet_platform::{mock::MockPlatformAdapter, PlatformError, PresenceSignals};
use pet_presence::*;
use serde_json::json;

fn sample(idle: u64) -> PresenceSignals {
    PresenceSignals {
        idle_ms: Some(idle),
        audio_active: Some(false),
        session_locked: Some(false),
        suspended: Some(false),
        display_off: Some(false),
        fullscreen_or_presentation: Some(false),
        sampled_at_ms: 0,
    }
}

fn video(idle: u64) -> PresenceSignals {
    PresenceSignals {
        audio_active: Some(true),
        ..sample(idle)
    }
}

#[tokio::test]
async fn work_video_audio_gap_and_silent_idle() {
    let adapter = MockPlatformAdapter::default();
    let mut engine = PresenceEngine::new();
    assert_eq!(engine.state(), Unknown);
    adapter.script_presence((0..=1200).map(|sec| {
        if sec == 0 {
            sample(0)
        } else {
            video(sec * 1000)
        }
    }));
    for sec in 0..=1200 {
        let s = engine.sample_from(&adapter, sec * 1000).await;
        if sec <= 30 {
            assert_eq!(s.state, Present);
            assert!((0.90..=0.98).contains(&s.confidence));
        } else {
            assert_eq!(s.state, LikelyPresent);
            assert!((0.60..=0.80).contains(&s.confidence));
        }
        assert_eq!(s.transition.is_some(), sec == 0 || sec == 31);
    }
    // A single audio gap does not persist. Long idle already exceeds 5 min.
    for (sec, audio, expected) in [
        (1201, false, LikelyPresent),
        (1202, true, LikelyPresent),
        (1203, false, LikelyPresent),
        (1204, false, Away),
        (1205, false, Present),
    ] {
        let idle = if sec == 1205 { 0 } else { sec * 1000 };
        adapter.script_presence([if audio { video(idle) } else { sample(idle) }]);
        let s = engine.sample_from(&adapter, (sec * 1000) as i64).await;
        assert_eq!(s.state, expected);
    }
    for (i, (idle, expected)) in [
        (30_000, Present),
        (31_000, LikelyPresent),
        (119_999, LikelyPresent),
        (120_000, LikelyPresent),
        (121_000, LikelyAway),
        (299_999, LikelyAway),
        (300_000, LikelyAway),
        (301_000, Away),
        (0, Present),
    ]
    .into_iter()
    .enumerate()
    {
        let s = engine.step(Ok(sample(idle)), 1_206_000 + i as i64 * 1000);
        assert_eq!(s.state, expected);
        if expected == LikelyAway {
            assert!((0.60..=0.75).contains(&s.confidence));
        }
        if expected == Away {
            assert!((0.80..=0.88).contains(&s.confidence) && s.confidence < 0.95);
            assert_eq!(s.transition.unwrap().from, LikelyAway);
        }
    }
}

#[test]
fn audio_expires_and_debounce_needs_matching_candidates() {
    let mut engine = PresenceEngine::new();
    for (i, (s, expected)) in [
        (video(1_799_999), LikelyPresent),
        (video(1_800_000), LikelyPresent),
        (video(1_801_000), Away),
        (sample(0), Present),
        (sample(120_000), Present),
        (sample(300_000), Present),
        (sample(301_000), Away),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(engine.step(Ok(s), i as i64 * 1000).state, expected);
    }
}

fn unknown(s: PresenceSnapshot) {
    assert_eq!((s.state, s.confidence), (Unknown, 0.0));
}

#[test]
fn recovery_grace_restarts_on_reentry_and_survives_sensor_failure() {
    for suspended in [true, false] {
        let mut engine = PresenceEngine::new();
        let blocked = PresenceSignals {
            idle_ms: None,
            session_locked: Some(true),
            suspended: Some(suspended),
            ..sample(0)
        };
        let s = engine.step(Ok(blocked.clone()), 0);
        assert_eq!(
            (s.state, s.confidence),
            if suspended {
                (Suspended, 0.98)
            } else {
                (Locked, 0.95)
            }
        );
        unknown(engine.step(Err(&PlatformError::Unsupported("sample")), 1));
        unknown(engine.step(Ok(sample(0)), 20_000));
        assert_eq!(engine.step(Ok(blocked), 21_000).state, s.state);
        unknown(engine.step(Ok(sample(0)), 22_000));
        unknown(engine.step(Ok(sample(0)), 31_999));
        assert_eq!(engine.step(Ok(sample(0)), 32_000).state, Present);
    }
}

#[test]
fn evidence_has_only_allowlisted_fields_even_on_fault() {
    let mut engine = PresenceEngine::new();
    let mut input = sample(119_999);
    input.audio_active = None;
    input.fullscreen_or_presentation = Some(true);
    let s = engine.step(Ok(input.clone()), 1);
    assert_eq!(s.state, LikelyPresent);
    assert!(s.focus_or_fullscreen_dnd);
    assert_eq!(
        s.evidence_json,
        json!({"idle_ms":119999,"audio_active":null,"session_locked":false,
        "display_off":false,"suspended":false,"focus_dnd":true})
    );
    input.idle_ms = Some(120_000);
    unknown(engine.step(Ok(input), 2));
    unknown(engine.step(
        Ok(PresenceSignals {
            idle_ms: None,
            ..sample(0)
        }),
        3,
    ));
    unknown(engine.step(
        Ok(PresenceSignals {
            display_off: Some(true),
            ..sample(0)
        }),
        4,
    ));
    let error = PlatformError::SensorUnavailable("private diagnostic".into());
    let fault = engine.step(Err(&error), 5);
    assert_eq!(
        fault.evidence_json,
        json!({"idle_ms":null,"audio_active":null,"session_locked":null,
        "display_off":null,"suspended":null,"focus_dnd":false})
    );
    unknown(fault);
}

fn snapshot(now: i64, idle: u64) -> PresenceSnapshot {
    PresenceEngine::new().step(Ok(sample(idle)), now)
}

fn locked(now: i64) -> PresenceSnapshot {
    PresenceEngine::new().step(
        Ok(PresenceSignals {
            session_locked: Some(true),
            idle_ms: None,
            ..sample(0)
        }),
        now,
    )
}

fn fault(now: i64) -> PresenceSnapshot {
    PresenceEngine::new().step(Err(&PlatformError::Unsupported("sample")), now)
}

#[test]
fn sitting_freezes_and_requires_continuous_away_or_lock_to_reset() {
    let mut tracker = SittingTracker::new(60_000);
    for s in [
        snapshot(0, 0),
        snapshot(30_000, 30_000),
        fault(40_000),
        snapshot(70_000, 0),
        snapshot(80_000, 0),
        snapshot(100_000, 300_000),
        fault(150_000),
        locked(160_000),
        locked(219_999),
    ] {
        tracker.observe(&s);
    }
    assert_eq!(tracker.sitting_ms(), 40_000);
    assert_eq!(tracker.observe(&locked(220_000)), 0);
}

#[test]
fn quiet_or_locked_is_only_inferred_until_confirmation() {
    for locked_only in [false, true] {
        let mut window = RestObservationWindow::new(180_000, true);
        let input = |t| {
            if locked_only {
                locked(t)
            } else {
                snapshot(t, 30_000 + t as u64)
            }
        };
        assert_eq!(window.observe(&input(0)), None);
        assert_eq!(window.observe(&input(179_999)), None);
        assert!(
            matches!(window.observe(&input(180_000)),Some(RestEvent::InferredRestCompleted {
            class:SystemInferred,confidence,needs_user_confirm:true
        }) if confidence > 0.0 && confidence < 0.95)
        );
        assert_eq!(window.observe(&snapshot(190_000, 0)), None);
        assert_eq!(
            window.confirm_by_user(),
            Some(RestEvent::Settled {
                class: UserConfirmed
            })
        );
        assert_eq!(window.skip(), None);
    }
}

#[test]
fn input_contradicts_rest_even_in_record_only_mode() {
    for strict in [false, true] {
        for idle in [0, 40_000] {
            let mut window = RestObservationWindow::new(180_000, strict);
            window.observe(&snapshot(0, 90_000));
            let input = snapshot(60_000, idle);
            assert_eq!(
                window.observe(&input),
                Some(RestEvent::CheatDetected {
                    evidence: input.evidence_json,
                    reset_timer: strict
                })
            );
            let event = window.observe(&snapshot(180_000, 120_000 + idle));
            if strict {
                assert_eq!(event, None);
                window.observe(&snapshot(240_000, 180_000 + idle));
                assert_eq!(window.outcome(), Some(SystemInferred));
            } else {
                assert_eq!(
                    event,
                    Some(RestEvent::Settled {
                        class: Unverifiable
                    })
                );
            }
        }
    }
}

#[test]
fn incomplete_evidence_never_counts_as_rest() {
    for t in [1, 180_000, 190_000] {
        let mut window = RestObservationWindow::new(180_000, true);
        window.observe(&locked(0));
        window.observe(&fault(t));
        window.observe(&locked(200_000));
        assert_eq!(window.outcome(), Some(Unverifiable));
    }
    let mut window = RestObservationWindow::new(180_000, false);
    assert_eq!(window.skip(), Some(RestEvent::Settled { class: Skipped }));
    assert_eq!(window.confirm_by_user(), None);
}

#[test]
fn countdown_is_distinct_from_confirmation() {
    use DrinkReminderStatus as Drink;
    use LookAwayStatus as Eyes;
    assert_eq!(Eyes::CountdownFinished.class(), CountdownCompleted);
    for class in [Drink::Confirmed.class(), Eyes::Confirmed.class()] {
        assert_eq!(class, UserConfirmed);
    }
    for class in [Drink::Skipped.class(), Eyes::Skipped.class()] {
        assert_eq!(class, Skipped);
    }
    for class in [
        Drink::Ignored.class(),
        Drink::TimedOut.class(),
        Drink::Unknown.class(),
        Eyes::Ignored.class(),
        Eyes::TimedOut.class(),
        Eyes::Unknown.class(),
    ] {
        assert_eq!(class, Unverifiable);
    }
}

#[test]
fn one_click_to_begin_rest_is_not_repeated_input() {
    let mut engine = PresenceEngine::new();
    let mut window = RestObservationWindow::new(180_000, true);
    for second in 0..=180 {
        let now = second * 1000;
        let event = window.observe(&engine.step(Ok(sample(now as u64)), now));
        if second < 180 {
            assert_eq!(event, None, "unexpected event at {second}s");
        }
    }
    assert_eq!(window.outcome(), Some(SystemInferred));
}

#[test]
fn recovery_after_expiry_cannot_restart_a_faulted_window() {
    let mut window = RestObservationWindow::new(180_000, true);
    window.observe(&snapshot(0, 60_000));
    window.observe(&fault(179_999));
    assert_eq!(
        window.observe(&snapshot(180_100, 0)),
        Some(RestEvent::Settled {
            class: Unverifiable
        })
    );
}
