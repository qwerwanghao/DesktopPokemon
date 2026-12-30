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
