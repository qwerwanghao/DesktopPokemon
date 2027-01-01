use pet_platform::{mock::MockPlatformAdapter, *};

#[tokio::test]
async fn virtual_clock_and_script_preserve_unknowns() {
    let p = MockPlatformAdapter::default();
    assert_eq!(p.platform_kind(), "linux_mock");
    #[cfg(not(windows))]
    assert_eq!(create_platform_adapter().platform_kind(), "linux_mock");
    let mut s = p.sample_presence().await.unwrap();
    s.idle_ms = Some(20_000);
    s.audio_active = Some(true);
    s.fullscreen_or_presentation = Some(true);
    let mut locked = s.clone();
    locked.suspended = Some(true);
    locked.display_off = Some(true);
    locked.session_locked = Some(true);
    locked.idle_ms = None;
    p.script_presence([s.clone(), locked.clone()]);
    assert_eq!(p.sample_presence().await.unwrap(), s);
    assert_eq!(p.sample_presence().await.unwrap(), locked);
    p.advance_ms(600);
    locked.sampled_at_ms += 600;
    assert_eq!(p.sample_presence().await.unwrap(), locked);
}

#[tokio::test]
async fn reversible_actions_and_uipi_denial() {
    let p = MockPlatformAdapter::default();
    let original = p.get_master_volume().await.unwrap();
    p.set_master_volume(0.1, true).await.unwrap();
    assert!(p.get_master_volume().await.unwrap().muted);
    assert!(p.set_master_volume(f32::NAN, false).await.is_err());
    p.set_master_volume(original.master_scalar, original.muted)
        .await
        .unwrap();
    assert_eq!(p.get_master_volume().await.unwrap(), original);
    p.inject_uipi_error(true);
    assert_eq!(
        p.minimize_foreground_window().await,
        Err(PlatformError::PrivilegeInsufficientUipi)
    );
    assert!(!p.is_minimized());
    assert_eq!(
        p.sample_presence().await.unwrap().session_locked,
        Some(false)
    );
    p.inject_uipi_error(false);
    let snap = p.minimize_foreground_window().await.unwrap();
    assert!(p.is_minimized());
    p.restore_window(&snap).await.unwrap();
    assert!(!p.is_minimized());
    p.media_play_pause().await.unwrap();
    p.lock_workstation().await.unwrap();
    let signals = p.sample_presence().await.unwrap();
    assert_eq!(
        (signals.audio_active, signals.session_locked),
        (Some(true), Some(true))
    );
    p.set_autostart(true).await.unwrap();
    assert!(p.get_autostart().await.unwrap());
    p.send_toast("hello", "world").await.unwrap();
    assert_eq!(
        p.take_toasts(),
        vec![("hello".to_owned(), "world".to_owned())]
    );
    assert!(matches!(
        p.dpapi_smoke_probe().await,
        Err(PlatformError::Unsupported(_))
    ));
}

#[tokio::test]
async fn mixed_dpi_taskbars_and_disconnect() {
    let p = MockPlatformAdapter::default();
    let primary = MonitorRect {
        dpi_scale: 1.5,
        ..p.list_monitors().await.unwrap().remove(0)
    };
    let secondary = MonitorRect {
        id: "left".into(),
        x: -1920,
        work_area_x: -1920,
        work_area_y: 40,
        dpi_scale: 1.,
        is_primary: false,
        ..primary.clone()
    };
    p.set_monitors(vec![secondary.clone(), primary.clone()]);
    let both = p.list_monitors().await.unwrap();
    assert_eq!(
        target_monitor(&both, "left").unwrap().stage_bounds(None),
        StageBounds {
            x: -320,
            y: 760,
            size: 320
        }
    );
    assert_eq!(secondary.stage_bounds(Some((-2000, -300))).y, 40);
    assert_eq!(
        primary.stage_bounds(Some((2000, 3000))),
        StageBounds {
            x: 1440,
            y: 560,
            size: 480
        }
    );
    p.set_monitors(vec![primary.clone()]);
    assert_eq!(
        target_monitor(&p.list_monitors().await.unwrap(), "left").unwrap(),
        &primary
    );
    assert!(target_monitor(&[], "left").is_err());
}

#[tokio::test]
async fn stage_anchor_preserves_travel_across_zoom_dpi_and_disconnect() {
    let main = MockPlatformAdapter::default()
        .list_monitors()
        .await
        .unwrap()
        .remove(0);
    let left = MonitorRect {
        id: r"\\.\DISPLAY2".into(),
        x: -1920,
        work_area_x: -1920,
        work_area_y: 40,
        is_primary: false,
        ..main.clone()
    };
    let a = left.stage_anchor(100, -1120, 400, false);
    assert!(a.valid());
    assert_eq!((a.x, a.y), (500_000, 500_000));
    assert_eq!(
        left.restore_stage(100, Some(&a)),
        StageBounds {
            x: -1120,
            y: 400,
            size: 320
        }
    );
    let hi = MonitorRect {
        dpi_scale: 1.5,
        ..left.clone()
    };
    assert_eq!(
        hi.restore_stage(150, Some(&a)),
        StageBounds {
            x: -1320,
            y: 200,
            size: 720
        }
    );
    let small = left.restore_stage(75, Some(&a));
    assert_eq!(
        small,
        StageBounds {
            x: -1080,
            y: 440,
            size: 240
        }
    );
    assert_eq!(
        stage_monitor(&[main.clone(), left.clone()], &small).unwrap(),
        &left
    );
    let only = [main.clone()];
    assert_eq!(stage_monitor(&only, &small).unwrap(), &main);
    assert_eq!(main.restore_stage(100, Some(&a)), main.stage_bounds(None));
    assert_eq!(left.restore_stage(75, Some(&a)), small);
}

#[tokio::test]
async fn stage_snap_is_optional_and_small_work_areas_are_safe() {
    let main = MockPlatformAdapter::default()
        .list_monitors()
        .await
        .unwrap()
        .remove(0);
    for &(x, y, snap, expected) in &[
        (12, 709, true, (0, 720)),
        (12, 709, false, (12, 709)),
        (13, 707, true, (13, 707)),
        (1900, -12, false, (1600, 0)),
    ] {
        let a = main.stage_anchor(100, x, y, snap);
        let b = main.restore_stage(100, Some(&a));
        assert_eq!((b.x, b.y), expected);
    }
    let tiny = MonitorRect {
        work_area_width: 150,
        work_area_height: 150,
        ..main
    };
    let a = tiny.stage_anchor(150, i32::MAX, i32::MIN, false);
    assert_eq!(
        tiny.restore_stage(150, Some(&a)),
        StageBounds {
            x: 0,
            y: 0,
            size: 150
        }
    );
}
