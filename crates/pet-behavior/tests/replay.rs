use pet_behavior::{BehaviorEvent::*, BehaviorId::*, *};
use pet_core::PresenceState::*;
use std::collections::BTreeMap;

fn context(now_ms: i64) -> BehaviorContext {
    BehaviorContext {
        presence: Present,
        confidence: 0.96,
        local_hour: ((now_ms / 3_600_000) % 24) as u8,
        local_minute: ((now_ms / 60_000) % 60) as u8,
        day_bucket: (now_ms / 86_400_000) as u64,
        focus_or_fullscreen_dnd: false,
        hidden: false,
        reminder_active: false,
        sitting_ms: 0,
        now_ms,
    }
}

fn bounds(state: &PetBehaviorState) {
    assert!((-0.6..=1.0).contains(&state.valence));
    assert!((0.0..=1.0).contains(&state.arousal));
    assert!((0.0..=1000.0).contains(&state.bond_score));
    for value in [
        state.energy,
        state.curiosity,
        state.boredom,
        state.attention,
    ] {
        assert!((0.0..=100.0).contains(&value));
    }
    assert!(state.compliance_streak >= 0 && state.cheat_count_7d >= 0);
    assert!((0.0..=5.0).contains(&state.cooldowns.bond_penalty_today));
}

fn paused(d: &BehaviorDirective) {
    assert_eq!(d.target_fps_tier, FpsTier::PausedZero);
    assert_eq!(d.animation_state, "quiet");
    assert!(
        d.behavior_id.is_none()
            && d.sfx_id.is_none()
            && d.bubble_text.is_none()
            && d.target_offset_x.is_none()
    );
}

// Independent oracle, so an accidental change to a catalog limit fails the replay.
fn limits(id: BehaviorId) -> (i64, u32) {
    match id {
        TaskbarWander => (8, 20),
        PeekCursor => (4, 30),
        StretchYawn => (12, 15),
        SpeciesSparkSneeze | SpeciesShadowFlicker => (15, 10),
        WelcomeBack => (10, u32::MAX),
        LateNightConcern => (45, 3),
    }
}

#[test]
fn full_day_render_only_replay() {
    assert_eq!(DOMAIN_DEPENDENCIES, &["pet-core"]);
    for species in [PetSpecies::Pikachu, PetSpecies::Gengar] {
        let mut engine = BehaviorEngine::with_seed(species.clone(), 0, 42);
        let mut triggered = BTreeMap::<BehaviorId, (i64, u32)>::new();
        let mut last_flush = 0;
        let mut sitting = 0;
        for tick in 0..17_280 {
            let now = tick * 5000;
            let mut ctx = context(now);
            let minute = now / 60_000;
            (ctx.presence, ctx.confidence) = match minute {
                0..420 | 1080..1110 => (Locked, 0.95),
                720..780 => (Away, 0.84),
                540..560 => (LikelyPresent, 0.70),
                _ if matches!(tick, 5040 | 5041 | 13320 | 13321) => (Unknown, 0.0),
                _ => (Present, 0.96),
            };
            if matches!(ctx.presence, Present | LikelyPresent) {
                sitting += 5000;
            } else {
                sitting = 0;
            }
            ctx.sitting_ms = sitting;
            ctx.focus_or_fullscreen_dnd = (600..660).contains(&minute);
            ctx.hidden = (800..820).contains(&minute);
            let event = match tick {
                5100..=5102 | 5700 | 7400 | 9850 | 16919 => Some(PetHead),
                6000 | 6900 | 7800 => Some(ReminderConfirmed),
                8300 | 11000 | 14000 => Some(CheatCaught),
                10000 => Some(ReminderSkipped),
                _ => None,
            };
            ctx.reminder_active = matches!(
                event,
                Some(ReminderConfirmed | CheatCaught | ReminderSkipped)
            );
            let d = engine.tick(&ctx, event);
            let state = engine.state();
            bounds(state);
            assert!(state.bond_score >= 95.0);
            assert!(engine.prompt_mood_summary().chars().count() <= 120);
            let flush = event.is_some() || now - last_flush >= 60_000;
            assert_eq!(engine.needs_persist(now), flush);
            if ctx.hidden || ctx.focus_or_fullscreen_dnd {
                paused(&d);
                assert!(state.attention <= 10.0);
            } else if ctx.reminder_active {
                assert_eq!(d.animation_state, "intervention_yield");
            }
            // Every runtime output must be a local rendering action.
            if let Some(id) = d.behavior_id {
                assert_eq!(serde_json::to_value(id).unwrap(), d.animation_state);
                let (minutes, cap) = limits(id);
                let (last, count) = triggered.entry(id).or_insert((-86_400_000, 0));
                assert!(
                    now - *last >= minutes * 60_000,
                    "{id:?} fired too soon at {now}"
                );
                *last = now;
                *count += 1;
                assert!(*count <= cap);
                assert_eq!(state.cooldowns.behaviors[&id].count_today, *count);
                match id {
                    SpeciesSparkSneeze => assert_eq!(
                        (&species, d.expression),
                        (&PetSpecies::Pikachu, Emotion::Playful)
                    ),
                    SpeciesShadowFlicker => assert_eq!(
                        (&species, d.expression),
                        (&PetSpecies::Gengar, Emotion::Mischievous)
                    ),
                    LateNightConcern => assert!(minute >= 1410 && ctx.presence == Present),
                    WelcomeBack => assert!(matches!(tick, 5042 | 9360 | 13322)),
                    PeekCursor => assert_eq!(ctx.presence, Present),
                    _ => {}
                }
            } else {
                assert!(matches!(
                    d.animation_state.as_str(),
                    "quiet" | "intervention_yield" | "pet_head" | "rest" | "sleep" | "idle"
                ));
            }
            if flush {
                engine.mark_persisted(now);
                last_flush = now;
            }
        }
        assert_eq!(triggered.len(), 6, "{species:?} {triggered:?}");
        assert_eq!(triggered[&WelcomeBack].1, 3);
        assert_eq!(engine.state().cheat_count_7d, 3);
    }
}

#[test]
fn guard_reminder_reaction_sleep_and_idle_priority() {
    let mut ctx = context(0);
    let mut e = BehaviorEngine::from_state(
        PetSpecies::Pikachu,
        PetBehaviorState {
            energy: 10.0,
            ..Default::default()
        },
        1,
    );
    ctx.reminder_active = true;
    ctx.hidden = true;
    paused(&e.tick(&ctx, Some(PetHead)));
    ctx.hidden = false;
    assert_eq!(
        e.tick(&ctx, Some(PetHead)).animation_state,
        "intervention_yield"
    );
    ctx.reminder_active = false;
    assert_eq!(e.tick(&ctx, Some(PetHead)).animation_state, "pet_head");
    assert_eq!(e.tick(&ctx, None).behavior_id, Some(StretchYawn));
    assert_eq!(
        e.tick(&context(5000), None).target_fps_tier,
        FpsTier::LowSleep
    );
    assert!(e.state().energy > 10.0);
    e.tick(&context(6_000), Some(DragStart));
    assert_eq!(e.tick(&context(7_000), None).animation_state, "sleep");
    let mut e = BehaviorEngine::with_seed(PetSpecies::Pikachu, 0, 1);
    assert_eq!(e.tick(&ctx, None).target_fps_tier, FpsTier::Idle);
    assert_eq!(
        e.tick(&context(1410 * 60_000), None).behavior_id,
        Some(StretchYawn)
    );
    assert_eq!(
        e.tick(&context(1410 * 60_000 + 5000), None).target_fps_tier,
        FpsTier::LowSleep
    );
}

#[test]
fn every_significant_event_requests_flush_until_acknowledged() {
    let mut e = BehaviorEngine::with_seed(PetSpecies::Gengar, 0, 0);
    for event in [
        PetHead,
        DragStart,
        DragRelease,
        DoubleClick,
        ChatMessage,
        VoicePtt,
        ReminderConfirmed,
        ReminderSkipped,
        CheatCaught,
        SwitchPet,
        Shutdown,
    ] {
        e.tick(&context(0), Some(event));
        assert!(e.needs_persist(0));
        e.tick(&context(0), None);
        assert!(e.needs_persist(0));
        e.mark_persisted(0);
        assert!(!e.needs_persist(0));
    }
    let d = e.tick(
        &context(1),
        Some(PresenceChanged {
            from: Away,
            to: Present,
        }),
    );
    assert_eq!(d.behavior_id, Some(WelcomeBack));
    assert!(!e.needs_persist(59_999));
    assert!(e.needs_persist(60_000));
}

#[test]
fn penalty_budget_and_rolling_week_survive_restore() {
    let mut e = BehaviorEngine::with_seed(PetSpecies::Pikachu, 0, 0);
    for _ in 0..100 {
        e.tick(&context(0), Some(CheatCaught));
    }
    assert_eq!(e.state().valence, -0.6);
    assert_eq!(e.state().bond_score, 95.0);
    let doc = serde_json::to_value(e.state()).unwrap();
    assert_eq!(doc["primary_emotion"], "annoyed");
    assert_eq!(
        serde_json::from_value::<CooldownState>(doc["cooldowns_json"].clone()).unwrap(),
        e.state().cooldowns
    );
    let mut e =
        BehaviorEngine::from_state(PetSpecies::Pikachu, serde_json::from_value(doc).unwrap(), 0);
    e.tick(&context(1000), Some(ReminderSkipped));
    assert_eq!(e.state().bond_score, 95.0);
    const DAY: i64 = 86_400_000;
    e.tick(&context(DAY), Some(CheatCaught));
    assert_eq!(e.state().bond_score, 94.0);
    e.tick(&context(6 * DAY), None);
    assert_eq!(e.state().cheat_count_7d, 101);
    e.tick(&context(7 * DAY), None);
    assert_eq!(e.state().cheat_count_7d, 1);
    e.tick(&context(8 * DAY), None);
    assert_eq!(e.state().cheat_count_7d, 0);
}

#[test]
fn caps_serialize_and_cooldown_spans_midnight() {
    let empty = serde_json::from_str::<CooldownState>("{}").unwrap();
    assert_eq!(empty, CooldownState::default());
    let mut e = BehaviorEngine::from_state(
        PetSpecies::Pikachu,
        PetBehaviorState {
            energy: 30.0,
            ..Default::default()
        },
        1,
    );
    let mut ctx = context(0);
    ctx.presence = LikelyPresent;
    for i in 0..16 {
        ctx.now_ms = i * 12 * 60_000;
        let d = e.tick(&ctx, None);
        assert_eq!(d.behavior_id == Some(StretchYawn), i < 15);
    }
    let mut restored: PetBehaviorState =
        serde_json::from_slice(&serde_json::to_vec(e.state()).unwrap()).unwrap();
    let entry = restored.cooldowns.behaviors.get_mut(&StretchYawn).unwrap();
    assert_eq!(entry.count_today, 15);
    entry.last_triggered_ms = Some(86_400_000 - 60_000);
    let mut e = BehaviorEngine::from_state(PetSpecies::Pikachu, restored, 1);
    ctx.day_bucket = 1;
    ctx.now_ms = 86_400_000;
    assert_ne!(e.tick(&ctx, None).behavior_id, Some(StretchYawn));
    ctx.now_ms += 11 * 60_000;
    assert_eq!(e.tick(&ctx, None).behavior_id, Some(StretchYawn));
    assert_eq!(e.state().cooldowns.behaviors[&StretchYawn].count_today, 1);
}

#[test]
fn emotions_are_reachable_and_species_actions_are_exclusive() {
    use Emotion::*;
    for (species, event, repeats, expected) in [
        (PetSpecies::Pikachu, None, 1, Content),
        (PetSpecies::Pikachu, Some(PetHead), 1, Playful),
        (PetSpecies::Gengar, Some(PetHead), 1, Mischievous),
        (PetSpecies::Pikachu, Some(ReminderConfirmed), 3, Proud),
        (PetSpecies::Pikachu, Some(ReminderSkipped), 4, Concerned),
        (PetSpecies::Gengar, Some(CheatCaught), 4, Annoyed),
    ] {
        let mut e = BehaviorEngine::with_seed(species, 0, 1);
        for _ in 0..repeats {
            e.tick(&context(0), event);
        }
        assert_eq!(e.state().primary_emotion, expected);
    }
    for (state, expected) in [
        (
            PetBehaviorState {
                energy: 10.0,
                ..Default::default()
            },
            Sleepy,
        ),
        (
            PetBehaviorState {
                valence: 0.8,
                ..Default::default()
            },
            Happy,
        ),
        (
            PetBehaviorState {
                boredom: 100.0,
                ..Default::default()
            },
            Bored,
        ),
    ] {
        let mut e = BehaviorEngine::from_state(PetSpecies::Pikachu, state, 1);
        e.tick(&context(0), None);
        assert_eq!(e.state().primary_emotion, expected);
    }
    let mut e = BehaviorEngine::with_seed(PetSpecies::Custom("local".into()), 0, 1);
    e.tick(&context(0), Some(PetHead));
    assert_eq!(e.tick(&context(1), None).behavior_id, None);
}

#[test]
fn exact_cooldown_and_cap_boundaries_for_every_action() {
    for id in BehaviorId::ALL {
        let (minutes, cap) = limits(id);
        let now = if id == LateNightConcern {
            1410 * 60_000
        } else {
            12 * 3_600_000
        };
        let mut state = PetBehaviorState {
            updated_at_ms: now,
            curiosity: 0.0,
            ..Default::default()
        };
        let mut species = PetSpecies::Pikachu;
        let mut event = None;
        match id {
            TaskbarWander => state.boredom = 100.0,
            PeekCursor => state.curiosity = 100.0,
            StretchYawn => state.energy = 30.0,
            SpeciesSparkSneeze => state.arousal = 1.0,
            SpeciesShadowFlicker => {
                species = PetSpecies::Gengar;
                state.arousal = 1.0;
            }
            WelcomeBack => {
                event = Some(PresenceChanged {
                    from: Locked,
                    to: Present,
                })
            }
            LateNightConcern => {}
        }
        let trigger = |elapsed: i64, count_today| {
            let mut s = state.clone();
            s.cooldowns.behaviors.insert(
                id,
                Cooldown {
                    last_triggered_ms: Some(now - elapsed),
                    count_today,
                },
            );
            let mut e = BehaviorEngine::from_state(species.clone(), s, 17);
            e.tick(&context(now), event).behavior_id
        };
        let cooldown = minutes * 60_000;
        assert_eq!(trigger(cooldown - 1, 0), None, "{id:?}");
        assert_eq!(trigger(cooldown, cap - 1), Some(id), "{id:?}");
        assert_eq!(
            trigger(cooldown, cap),
            (id == WelcomeBack).then_some(id),
            "{id:?}"
        );
    }
}

#[test]
fn same_seed_replays_the_same_directives_and_clamps_imports() {
    let state = PetBehaviorState {
        valence: -1.0,
        energy: f64::INFINITY,
        bond_score: 1001.0,
        arousal: f64::NAN,
        boredom: 110.0,
        curiosity: 95.0,
        attention: -10.0,
        compliance_streak: i64::MAX,
        ..Default::default()
    };
    let mut a = BehaviorEngine::from_state(PetSpecies::Pikachu, state.clone(), 88);
    let mut b = BehaviorEngine::from_state(PetSpecies::Pikachu, state, 88);
    bounds(a.state());
    for tick in 0..500 {
        let ctx = context(tick * 5000);
        let event = (tick == 50).then_some(ReminderConfirmed);
        assert_eq!(a.tick(&ctx, event), b.tick(&ctx, event));
        assert_eq!(a.state(), b.state());
        bounds(a.state());
    }
}
