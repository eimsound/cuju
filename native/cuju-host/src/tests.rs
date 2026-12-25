//! Unit and FFI integration tests for the host library.

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use cuju_platform::{
    CodecError, EffectCmd, EffectEvent, FRAME_DELAY_NONE, FrameFlags, FrameHeader, HostAppConfig,
    InputEvent, NotificationCmd, PROTOCOL_VERSION, Platform, PlatformCmd, PlatformError,
    PlatformWaker, PresentPayload, Quad, RenderMode, Renderer, SceneData, SurfaceSize,
    SystemAppearance, TitleBarStyle, WindowConfig, decode_effect_event_batch,
    decode_host_app_config, decode_input_events, decode_poll_payload, encode_effect_batch,
    encode_host_app_config, encode_platform_cmds, encode_present_payload_into, encode_scene,
};
use cuju_runner::{
    HostAsyncMessage, RENDER_FLAG_FORCE_FULL_REBUILD, RewakeOnDrainWaker, RunnerMode,
    ServicesBridge,
};
use cuju_testing::{HeadlessPlatform, HeadlessWindow, SoftwareRenderer};

use crate::env_overrides::{ResolvedEnvConfig, resolve_env_config};
use crate::ffi::{
    bytes_from_raw, bytes_from_raw_mut, cuju_host_close, cuju_host_load_state,
    cuju_host_load_state_len, cuju_host_open, cuju_host_poll_len, cuju_host_poll_read,
    cuju_host_present, cuju_host_save_state, simulate_session_panic_for_test,
};
use crate::native::NativeCore;
#[cfg(unix)]
use crate::reload::is_sigterm_handler_installed;
use crate::reload::{is_reload_requested, reset_reload_for_test, trigger_reload_for_test};
use crate::runner::BackendRunner;
use crate::session::{HostBackend, HostSession, prev_state_file_path};
use crate::{CUJU_HOST_CONFIG_VERSION, CUJU_HOST_ERR, CUJU_HOST_RELOAD};

static ENV_LOCK: StdMutex<()> = StdMutex::new(());

fn temp_path(name: &str) -> PathBuf {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    env::temp_dir().join(format!(
        "cuju_host_test_{}_{nanoseconds}_{name}",
        std::process::id()
    ))
}

#[test]
fn config_wire_codec_roundtrip_and_rejection() {
    let config = HostAppConfig {
        title: String::from("Cuju Host Test"),
        app_id: String::from("org.cuju.host_test"),
        width: 800,
        height: 600,
        minimum_width: 320,
        minimum_height: 240,
        dark_mode: Some(true),
        title_bar: TitleBarStyle::Custom,
    };
    let encoded = encode_host_app_config(&config);
    let decoded = decode_host_app_config(&encoded).expect("decode valid config");
    assert_eq!(decoded, config);

    assert!(decode_host_app_config(&encoded[..16]).is_err());
    let mut with_trailing = encoded.clone();
    with_trailing.push(0xAA);
    assert!(decode_host_app_config(&with_trailing).is_err());

    let with_field = |offset: usize, value: u32| {
        let mut bytes = encoded.clone();
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        decode_host_app_config(&bytes)
    };
    for version in [1, CUJU_HOST_CONFIG_VERSION + 1] {
        assert_eq!(
            with_field(4, version),
            Err(CodecError::UnsupportedVersion {
                expected: CUJU_HOST_CONFIG_VERSION,
                actual: version,
            })
        );
    }
    assert_eq!(
        with_field(24, 3),
        Err(CodecError::InvalidValue {
            field: "theme mode",
            value: 3,
        })
    );
    assert_eq!(
        with_field(28, 2),
        Err(CodecError::InvalidValue {
            field: "title bar style",
            value: 2,
        })
    );
}

#[test]
fn every_dark_mode_choice_survives_the_wire_and_the_environment() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    for dark_mode in [None, Some(false), Some(true)] {
        let encoded = encode_host_app_config(&HostAppConfig {
            dark_mode,
            ..HostAppConfig::default()
        });
        let config = decode_host_app_config(&encoded).expect("decode valid config");
        assert_eq!(config.dark_mode, dark_mode);

        unsafe { env::remove_var("CUJU_DARK_MODE") };
        assert_eq!(resolve_env_config(&config).dark_mode, dark_mode);
        for (value, forced) in [("0", false), ("1", true)] {
            unsafe { env::set_var("CUJU_DARK_MODE", value) };
            assert_eq!(resolve_env_config(&config).dark_mode, Some(forced));
        }
        unsafe { env::remove_var("CUJU_DARK_MODE") };
    }
}

/// The dark bit of the appearance events in `inputs`, oldest first.
fn appearances(inputs: &[InputEvent]) -> Vec<bool> {
    inputs
        .iter()
        .filter_map(|event| match event {
            InputEvent::Appearance { dark, .. } => Some(*dark),
            _ => None,
        })
        .collect()
}

#[test]
fn desktop_changes_keep_a_forced_theme_and_are_followed_otherwise() {
    for (dark_mode, expected) in [
        (None, [true, false]),
        (Some(false), [false, false]),
        (Some(true), [true, true]),
    ] {
        let environment_config = ResolvedEnvConfig {
            dark_mode,
            ..resolve_env_config(&HostAppConfig::default())
        };
        let platform = HeadlessPlatform::new();
        let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));
        let services = ServicesBridge::new_headless(Some(Arc::clone(&waker)));
        let mut runner = BackendRunner::build(
            platform,
            waker,
            &WindowConfig::default(),
            Some(SoftwareRenderer::default()),
            None,
            services,
            &environment_config,
            SystemAppearance {
                dark: true,
                ..SystemAppearance::default()
            },
            false,
            None,
        )
        .expect("build runner");

        let mut core = runner.inner.borrow_mut();
        let window_dark =
            |core: &NativeCore<_, _>| core.engine.window().map(HeadlessWindow::dark_appearance);
        assert_eq!(
            window_dark(&core),
            Some(expected[0]),
            "start, {dark_mode:?}"
        );

        let mut payload = Vec::new();
        core.build_poll_payload(0, &mut payload);
        let decoded_poll = decode_poll_payload(&payload).expect("poll payload");
        let first_inputs = decode_input_events(decoded_poll.input_events_bytes);
        assert_eq!(
            appearances(&first_inputs.expect("decode inputs")),
            [expected[0]],
            "first frame, {dark_mode:?}"
        );

        core.engine
            .async_inbox()
            .lock()
            .expect("lock inbox")
            .push_back(HostAsyncMessage::AppearanceChanged(SystemAppearance {
                dark: false,
                accent_rgba8: 0x1122_33FF,
                ..SystemAppearance::default()
            }));
        core.engine.drain_async_messages();
        assert_eq!(
            window_dark(&core),
            Some(expected[1]),
            "change, {dark_mode:?}"
        );
        assert_eq!(
            appearances(core.engine.pending_inputs()),
            [expected[1]],
            "change, {dark_mode:?}"
        );
        assert!(core.engine.pending_inputs().iter().any(|event| matches!(
            event,
            InputEvent::Appearance {
                accent_rgba8: 0x1122_33FF,
                ..
            }
        )));
        drop(core);
        runner.shutdown();
    }
}

#[test]
fn ffi_headless_open_poll_present_save_load_reload_and_close() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    reset_reload_for_test();

    let state_file = temp_path("state.bin");
    let screenshot_file = temp_path("shot.png");

    unsafe {
        env::set_var("CUJU_HEADLESS", "1");
        env::set_var("CUJU_FRAMES", "2");
        env::set_var("CUJU_WIDTH", "320");
        env::set_var("CUJU_HEIGHT", "200");
        env::set_var("CUJU_STATE_FILE", &state_file);
        env::set_var("CUJU_SCREENSHOT", &screenshot_file);
        env::remove_var("CUJU_TITLE");
    }

    let config = HostAppConfig {
        title: String::from("FFI Roundtrip"),
        app_id: String::from("org.cuju.ffi_test"),
        width: 640,
        height: 480,
        minimum_width: 200,
        minimum_height: 150,
        dark_mode: None,
        title_bar: TitleBarStyle::System,
    };
    let config_bytes = encode_host_app_config(&config);

    // Null-pointer safety
    assert_eq!(unsafe { cuju_host_open(std::ptr::null(), 16) }, 0);
    assert_eq!(cuju_host_poll_len(0), CUJU_HOST_ERR);
    assert_eq!(cuju_host_close(99999), CUJU_HOST_ERR);

    // Session 1: open -> no prior state -> poll -> present -> save_state -> reload signal -> close
    let first_handle = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(first_handle, 0);
    assert_eq!(cuju_host_load_state_len(first_handle), 0);

    let first_poll_length = cuju_host_poll_len(first_handle);
    assert!((72..CUJU_HOST_RELOAD).contains(&first_poll_length));
    let mut poll_buffer = vec![0u8; first_poll_length as usize];
    assert_eq!(
        unsafe {
            cuju_host_poll_read(
                first_handle,
                poll_buffer.as_mut_ptr(),
                poll_buffer.len() as u64,
            )
        },
        first_poll_length
    );

    // Verify poll payload decodes cleanly with initial FrameHeader + Resize/Appearance/Tick inputs
    let decoded_poll = decode_poll_payload(&poll_buffer).expect("poll payload");
    assert_eq!(decoded_poll.header.frame_id, 1);
    assert_ne!(
        decoded_poll.header.render_mode & RENDER_FLAG_FORCE_FULL_REBUILD,
        0
    );
    let events =
        cuju_platform::decode_input_events(decoded_poll.input_events_bytes).expect("decode inputs");
    assert!(events.iter().any(|event| matches!(
        event,
        InputEvent::Resize {
            width_pixels: 320,
            height_pixels: 200,
            ..
        }
    )));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, InputEvent::Tick { .. }))
    );

    // Present a real SceneData with one quad + SetTitle
    let mut scene = SceneData::default();
    scene.quads.push(Quad {
        order: 1,
        bounds: [10.0, 10.0, 100.0, 50.0],
        background: [0.2, 0.5, 0.9, 1.0],
        ..Quad::default()
    });
    let scene_bytes = encode_scene(&scene);
    let platform_bytes = encode_platform_cmds(&[PlatformCmd::SetTitle {
        title: String::from("Updated Title"),
    }]);
    let present_header = FrameHeader {
        frame_id: 1,
        next_frame_delay_ms: FRAME_DELAY_NONE,
        protocol_version: PROTOCOL_VERSION,
        render_mode: RenderMode::GpuScene.as_u32(),
        flags: FrameFlags::HAS_FRAME_CHANGES.bits() | FrameFlags::FULL_REDRAW.bits(),
        clear_color_rgba8: 0x1020_30FF,
        quad_count: 1,
        ..FrameHeader::default()
    };
    let mut present_buffer = Vec::new();
    encode_present_payload_into(
        &mut present_buffer,
        &PresentPayload {
            header: present_header,
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &platform_bytes,
            a11y_bytes: &[],
            effect_commands_bytes: &[],
        },
    );

    assert_eq!(
        unsafe {
            cuju_host_present(
                first_handle,
                present_buffer.as_ptr(),
                present_buffer.len() as u64,
            )
        },
        0
    );

    // Simulate SIGTERM reload request -> poll_len returns CUJU_HOST_RELOAD -> save_state -> close
    trigger_reload_for_test();
    assert_eq!(cuju_host_poll_len(first_handle), CUJU_HOST_RELOAD);

    let snapshot = b"hot-reload-state-v1";
    assert_eq!(
        unsafe { cuju_host_save_state(first_handle, snapshot.as_ptr(), snapshot.len() as u64) },
        0
    );
    assert_eq!(cuju_host_close(first_handle), 0);
    assert!(
        screenshot_file.is_file(),
        "headless screenshot must be written on close"
    );

    // Session 2: restore state from CUJU_STATE_FILE, verify bytes match, then finish 2 frames -> quit (0)
    reset_reload_for_test();
    let second_handle = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(second_handle, 0);
    let restored_length = cuju_host_load_state_len(second_handle);
    assert_eq!(restored_length, snapshot.len() as u64);
    let mut restored = vec![0u8; restored_length as usize];
    assert_eq!(
        unsafe {
            cuju_host_load_state(second_handle, restored.as_mut_ptr(), restored.len() as u64)
        },
        restored_length
    );
    assert_eq!(&restored, snapshot);

    for _ in 0..2 {
        let poll_length = cuju_host_poll_len(second_handle);
        assert!((72..CUJU_HOST_RELOAD).contains(&poll_length));
        assert_eq!(
            unsafe {
                cuju_host_present(
                    second_handle,
                    present_buffer.as_ptr(),
                    present_buffer.len() as u64,
                )
            },
            0
        );
    }
    // Frame budget (2) exhausted -> poll_len returns 0 (clean quit)
    assert_eq!(cuju_host_poll_len(second_handle), 0);
    assert_eq!(cuju_host_close(second_handle), 0);

    let _ = fs::remove_file(&state_file);
    let _ = fs::remove_file(&screenshot_file);
    unsafe {
        env::remove_var("CUJU_HEADLESS");
        env::remove_var("CUJU_FRAMES");
        env::remove_var("CUJU_WIDTH");
        env::remove_var("CUJU_HEIGHT");
        env::remove_var("CUJU_STATE_FILE");
        env::remove_var("CUJU_SCREENSHOT");
    }
}

#[test]
fn headless_session_answers_every_effect_once() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    reset_reload_for_test();
    unsafe {
        env::set_var("CUJU_HEADLESS", "1");
        env::set_var("CUJU_FRAMES", "8");
        env::remove_var("CUJU_STATE_FILE");
        env::remove_var("CUJU_SCREENSHOT");
    }
    let config = HostAppConfig {
        title: String::from("Effects"),
        app_id: String::from("org.cuju.effects_test"),
        width: 64,
        height: 64,
        minimum_width: 1,
        minimum_height: 1,
        dark_mode: None,
        title_bar: TitleBarStyle::System,
    };
    let mut session = HostSession::open(&config).expect("open headless session");

    let mut present_buffer = Vec::new();
    let mut submit = |session: &mut HostSession, commands: &[EffectCmd]| {
        let header = FrameHeader {
            next_frame_delay_ms: FRAME_DELAY_NONE,
            protocol_version: PROTOCOL_VERSION,
            render_mode: RenderMode::GpuScene.as_u32(),
            ..FrameHeader::default()
        };
        let effect_bytes = encode_effect_batch(commands);
        encode_present_payload_into(
            &mut present_buffer,
            &PresentPayload {
                header,
                scene_bytes: &[],
                paint_sink_bytes: &[],
                platform_commands_bytes: &[],
                a11y_bytes: &[],
                effect_commands_bytes: &effect_bytes,
            },
        );
        session.present(&present_buffer).expect("present");
    };

    let mut seen = Vec::new();
    for frame in 0..8 {
        let length = session.poll_len().expect("poll");
        let mut payload = vec![0u8; length as usize];
        session.poll_read(&mut payload).expect("read poll");
        let decoded_poll = decode_poll_payload(&payload).expect("poll payload");
        let effects = decoded_poll.effect_events_bytes;
        if !effects.is_empty() {
            for event in decode_effect_event_batch(effects).expect("decode events") {
                seen.push((frame, event));
            }
        }
        if frame == 0 {
            submit(
                &mut session,
                &[
                    EffectCmd::Delay {
                        task_id: 1,
                        delay_milliseconds: 40,
                    },
                    EffectCmd::ReadFile {
                        task_id: 2,
                        path: String::from("/nowhere"),
                    },
                    EffectCmd::StorageGet {
                        task_id: 3,
                        key: String::from("missing"),
                    },
                    EffectCmd::Notification {
                        task_id: 4,
                        command: NotificationCmd::Withdraw { notification_id: 9 },
                    },
                ],
            );
        } else {
            submit(&mut session, &[]);
        }
    }
    session.close();
    unsafe {
        env::remove_var("CUJU_HEADLESS");
        env::remove_var("CUJU_FRAMES");
    }

    assert_eq!(seen.len(), 4, "{seen:?}");
    assert!(matches!(
        seen[0],
        (
            1,
            EffectEvent::StorageValue {
                task_id: 3,
                found: false,
                ..
            }
        )
    ));
    assert!(matches!(
        seen[1],
        (
            1,
            EffectEvent::TaskError {
                task_id: 2,
                error_code: 501,
                ..
            }
        )
    ));
    assert!(matches!(
        seen[2],
        (
            1,
            EffectEvent::TaskError {
                task_id: 4,
                error_code: 501,
                ..
            }
        )
    ));
    assert!(matches!(
        seen[3],
        (3, EffectEvent::TimerFired { task_id: 1 })
    ));
}

#[test]
fn ffi_oversized_slice_len_is_rejected_without_ub() {
    let mut dummy: u8 = 0x5A;
    let pointer: *const u8 = &dummy;
    let mutable_pointer: *mut u8 = &mut dummy;
    let over_isize = (isize::MAX as u64) + 1;

    assert!(unsafe { bytes_from_raw(pointer, u64::MAX) }.is_none());
    assert!(unsafe { bytes_from_raw(pointer, over_isize) }.is_none());
    assert!(unsafe { bytes_from_raw_mut(mutable_pointer, u64::MAX) }.is_none());
    assert!(unsafe { bytes_from_raw_mut(mutable_pointer, over_isize) }.is_none());

    assert_eq!(unsafe { cuju_host_open(pointer, u64::MAX) }, 0);
    assert_eq!(unsafe { cuju_host_open(pointer, over_isize) }, 0);
    assert_eq!(
        unsafe { cuju_host_load_state(1, mutable_pointer, u64::MAX) },
        CUJU_HOST_ERR
    );
    assert_eq!(
        unsafe { cuju_host_save_state(1, pointer, u64::MAX) },
        CUJU_HOST_ERR
    );
    assert_eq!(
        unsafe { cuju_host_poll_read(1, mutable_pointer, u64::MAX) },
        CUJU_HOST_ERR
    );
    assert_eq!(
        unsafe { cuju_host_present(1, pointer, u64::MAX) },
        CUJU_HOST_ERR
    );
}

#[test]
fn present_error_records_fatal_error_and_fails_subsequent_poll_len() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    reset_reload_for_test();
    unsafe {
        env::set_var("CUJU_HEADLESS", "1");
        env::set_var("CUJU_FRAMES", "4");
        env::remove_var("CUJU_TITLE");
        env::remove_var("CUJU_STATE_FILE");
        env::remove_var("CUJU_SCREENSHOT");
    }

    let config = HostAppConfig::default();
    let config_bytes = encode_host_app_config(&config);
    let handle = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(handle, 0);

    let poll_length = cuju_host_poll_len(handle);
    assert!((72..CUJU_HOST_RELOAD).contains(&poll_length));

    // Present truncated/malformed payload -> must return CUJU_HOST_ERR and latch fatal_error
    let bad_payload = [0xDEu8, 0xAD, 0xBE, 0xEF];
    assert_eq!(
        unsafe { cuju_host_present(handle, bad_payload.as_ptr(), bad_payload.len() as u64) },
        CUJU_HOST_ERR
    );

    // Subsequent poll_len must return CUJU_HOST_ERR (repeatedly, even if reload is triggered)
    assert_eq!(cuju_host_poll_len(handle), CUJU_HOST_ERR);
    trigger_reload_for_test();
    assert_eq!(cuju_host_poll_len(handle), CUJU_HOST_ERR);
    reset_reload_for_test();

    assert_eq!(cuju_host_close(handle), 0);

    unsafe {
        env::remove_var("CUJU_HEADLESS");
        env::remove_var("CUJU_FRAMES");
    }
}

#[test]
fn cuju_title_env_override_persists_across_frame_1_and_allows_dynamic_set_title() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    reset_reload_for_test();
    unsafe {
        env::set_var("CUJU_HEADLESS", "1");
        env::set_var("CUJU_FRAMES", "2");
        env::set_var("CUJU_TITLE", "Env Override Title");
        env::remove_var("CUJU_STATE_FILE");
        env::remove_var("CUJU_SCREENSHOT");
    }

    let config = HostAppConfig {
        title: String::from("App Config Title"),
        ..HostAppConfig::default()
    };
    let mut session = HostSession::open(&config).expect("open headless session");

    let first_poll_length = session.poll_len().expect("poll frame 1");
    assert!((72..CUJU_HOST_RELOAD).contains(&first_poll_length));

    // Frame 1 with empty platform_cmds (no redundant SetTitle from host.clvr)
    let scene_bytes = encode_scene(&SceneData::default());
    let header = FrameHeader {
        frame_id: 1,
        next_frame_delay_ms: FRAME_DELAY_NONE,
        protocol_version: PROTOCOL_VERSION,
        render_mode: RenderMode::GpuScene.as_u32(),
        flags: FrameFlags::FULL_REDRAW.bits(),
        clear_color_rgba8: 0x0000_00FF,
        ..FrameHeader::default()
    };
    let mut frame1 = Vec::new();
    encode_present_payload_into(
        &mut frame1,
        &PresentPayload {
            header,
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &[],
            a11y_bytes: &[],
            effect_commands_bytes: &[],
        },
    );
    session.present(&frame1).expect("present frame 1");

    let HostBackend::HeadlessSoftware(ref runner) = session.backend else {
        panic!("expected HeadlessSoftware backend");
    };
    assert_eq!(runner.headless_summary().2, "Env Override Title");

    // Frame 2 with explicit dynamic PlatformCmd::SetTitle still updates title at runtime
    let second_poll_length = session.poll_len().expect("poll frame 2");
    assert!((72..CUJU_HOST_RELOAD).contains(&second_poll_length));
    let platform_bytes = encode_platform_cmds(&[PlatformCmd::SetTitle {
        title: String::from("Dynamic View Title"),
    }]);
    let mut frame2 = Vec::new();
    encode_present_payload_into(
        &mut frame2,
        &PresentPayload {
            header,
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &platform_bytes,
            a11y_bytes: &[],
            effect_commands_bytes: &[],
        },
    );
    session.present(&frame2).expect("present frame 2");

    let HostBackend::HeadlessSoftware(ref runner) = session.backend else {
        panic!("expected HeadlessSoftware backend");
    };
    assert_eq!(runner.headless_summary().2, "Dynamic View Title");
    session.close();

    unsafe {
        env::remove_var("CUJU_HEADLESS");
        env::remove_var("CUJU_FRAMES");
        env::remove_var("CUJU_TITLE");
    }
}

#[test]
fn surface_lost_without_renderer_factory_propagates_resize_error() {
    use cuju_platform::{TextureFormat, TextureId};

    struct FailingResizeRenderer;

    impl Renderer for FailingResizeRenderer {
        fn max_texture_size(&self) -> u32 {
            4096
        }

        fn resize(&mut self, _size: SurfaceSize) -> Result<(), PlatformError> {
            Err(PlatformError::Backend(String::from("mock resize failure")))
        }

        fn render(
            &mut self,
            _scene: &SceneData,
            _clear_rgba: [f32; 4],
        ) -> Result<(), PlatformError> {
            Err(PlatformError::SurfaceLost(String::from(
                "mock surface lost",
            )))
        }

        fn render_to_pixels(
            &mut self,
            _scene: &SceneData,
            _size: SurfaceSize,
            _clear_rgba: [f32; 4],
            _output_rgba_premultiplied: &mut [u8],
        ) -> Result<(), PlatformError> {
            Ok(())
        }

        fn create_texture(
            &mut self,
            _size: SurfaceSize,
            _format: TextureFormat,
            _mipmapped: bool,
        ) -> Result<TextureId, PlatformError> {
            Ok(TextureId(1))
        }

        fn update_texture(
            &mut self,
            _id: TextureId,
            _x: u32,
            _y: u32,
            _width: u32,
            _height: u32,
            _data: &[u8],
        ) -> Result<(), PlatformError> {
            Ok(())
        }

        fn destroy_texture(&mut self, _id: TextureId) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    let platform = HeadlessPlatform::new();
    let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));
    let services = ServicesBridge::new_headless(Some(Arc::clone(&waker)));
    let environment_config = ResolvedEnvConfig {
        mode: RunnerMode::HeadlessSoftware,
        width: 320,
        height: 200,
        minimum_width: None,
        minimum_height: None,
        scale: 1.0,
        title: String::from("SurfaceLost Test"),
        app_id: String::from("org.cuju.surface_lost"),
        dark_mode: Some(false),
        title_bar: TitleBarStyle::System,
        maximum_frames: 2,
        screenshot_path: None,
        state_file: None,
        storage_directory: None,
        performance_hud: false,
        disable_memoization: false,
        disable_patch: false,
        test_paint_sink: false,
        auto_quit_milliseconds: None,
    };
    let window_config = WindowConfig {
        title: environment_config.title.clone(),
        app_id: environment_config.app_id.clone(),
        size: SurfaceSize {
            width: 320,
            height: 200,
        },
        ..WindowConfig::default()
    };

    let mut runner = BackendRunner::build(
        platform,
        waker,
        &window_config,
        Some(FailingResizeRenderer),
        None,
        services,
        &environment_config,
        SystemAppearance::default(),
        false,
        None,
    )
    .expect("build runner");

    let scene_bytes = encode_scene(&SceneData::default());
    let header = FrameHeader {
        frame_id: 1,
        next_frame_delay_ms: FRAME_DELAY_NONE,
        protocol_version: PROTOCOL_VERSION,
        render_mode: RenderMode::GpuScene.as_u32(),
        flags: FrameFlags::FULL_REDRAW.bits(),
        clear_color_rgba8: 0x0000_00FF,
        ..FrameHeader::default()
    };
    let mut frame = Vec::new();
    encode_present_payload_into(
        &mut frame,
        &PresentPayload {
            header,
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &[],
            a11y_bytes: &[],
            effect_commands_bytes: &[],
        },
    );

    let error = runner
        .present(&frame)
        .expect_err("resize failure during SurfaceLost without factory must propagate");
    assert!(
        error.contains("mock resize failure"),
        "unexpected err: {error}"
    );
    assert!(runner.inner.borrow().engine.quit_requested());
    assert!(runner.inner.borrow().engine.fatal_error().is_some());
    runner.shutdown();
}

#[test]
fn coalesced_pointer_moves_deferred_resize_and_unchanged_frame_skip() {
    use cuju_platform::{DamageRect, KeyModifiers, TextureFormat, TextureId, WindowEvent};

    struct CountingRenderer {
        resizes: Arc<StdMutex<Vec<SurfaceSize>>>,
        renders: Arc<StdMutex<usize>>,
    }

    impl Renderer for CountingRenderer {
        fn max_texture_size(&self) -> u32 {
            4096
        }
        fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
            self.resizes.lock().unwrap().push(size);
            Ok(())
        }
        fn render(
            &mut self,
            _scene: &SceneData,
            _clear_rgba: [f32; 4],
        ) -> Result<(), PlatformError> {
            *self.renders.lock().unwrap() += 1;
            Ok(())
        }
        fn render_to_pixels(
            &mut self,
            _scene: &SceneData,
            _size: SurfaceSize,
            _clear_rgba: [f32; 4],
            _output_rgba_premultiplied: &mut [u8],
        ) -> Result<(), PlatformError> {
            *self.renders.lock().unwrap() += 1;
            Ok(())
        }
        fn create_texture(
            &mut self,
            _size: SurfaceSize,
            _format: TextureFormat,
            _mipmapped: bool,
        ) -> Result<TextureId, PlatformError> {
            Ok(TextureId(1))
        }
        fn update_texture(
            &mut self,
            _id: TextureId,
            _x: u32,
            _y: u32,
            _width: u32,
            _height: u32,
            _data: &[u8],
        ) -> Result<(), PlatformError> {
            Ok(())
        }
        fn destroy_texture(&mut self, _id: TextureId) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    let resizes = Arc::new(StdMutex::new(Vec::new()));
    let renders = Arc::new(StdMutex::new(0usize));
    let platform = HeadlessPlatform::new();
    let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));
    let services = ServicesBridge::new_headless(Some(Arc::clone(&waker)));
    let environment_config = ResolvedEnvConfig {
        mode: RunnerMode::HeadlessSoftware,
        width: 400,
        height: 300,
        minimum_width: None,
        minimum_height: None,
        scale: 1.0,
        title: String::from("Perf Test"),
        app_id: String::from("org.cuju.perf"),
        dark_mode: Some(false),
        title_bar: TitleBarStyle::System,
        maximum_frames: 4,
        screenshot_path: None,
        state_file: None,
        storage_directory: None,
        performance_hud: false,
        disable_memoization: false,
        disable_patch: false,
        test_paint_sink: false,
        auto_quit_milliseconds: None,
    };
    let window_config = WindowConfig {
        title: environment_config.title.clone(),
        app_id: environment_config.app_id.clone(),
        size: SurfaceSize {
            width: 400,
            height: 300,
        },
        ..WindowConfig::default()
    };

    let mut runner = BackendRunner::build(
        platform,
        waker,
        &window_config,
        Some(CountingRenderer {
            resizes: Arc::clone(&resizes),
            renders: Arc::clone(&renders),
        }),
        None,
        services,
        &environment_config,
        SystemAppearance::default(),
        false,
        None,
    )
    .expect("build runner");

    // 1. 50 rapid PointerMove events coalesce into 1 with the latest coordinates.
    {
        let mut core = runner.inner.borrow_mut();
        for i in 0..50u32 {
            core.handle_window_event(
                1,
                WindowEvent::PointerMove {
                    x: i as f32,
                    y: (i * 2) as f32,
                    modifiers: KeyModifiers::empty(),
                },
            );
        }
        assert_eq!(core.engine.pending_inputs().len(), 1);
        assert!(matches!(
            core.engine.pending_inputs()[0],
            InputEvent::PointerMove { x, y, .. } if (x - 49.0).abs() < 0.01 && (y - 98.0).abs() < 0.01
        ));
        core.engine.clear_pending_inputs();

        // 2. 5 rapid Resize events do NOT call renderer.resize eagerly and coalesce input events.
        for width in [420, 440, 460, 480, 500] {
            core.handle_window_event(
                1,
                WindowEvent::Resize {
                    width_pixels: width,
                    height_pixels: 360,
                    scale: 1.0,
                },
            );
        }
        assert_eq!(core.engine.pending_inputs().len(), 1);
        assert!(matches!(
            core.engine.pending_inputs()[0],
            InputEvent::Resize {
                width_pixels: 500,
                height_pixels: 360,
                ..
            }
        ));
        assert!(
            resizes.lock().unwrap().is_empty(),
            "renderer.resize must be deferred until render_scene"
        );
    }

    let make_frame = |frame_id: u64, flags: FrameFlags, scene: &SceneData| {
        let scene_bytes = encode_scene(scene);
        let header = FrameHeader {
            frame_id,
            next_frame_delay_ms: FRAME_DELAY_NONE,
            protocol_version: PROTOCOL_VERSION,
            render_mode: RenderMode::GpuScene.as_u32(),
            flags: flags.bits(),
            clear_color_rgba8: 0x1020_30FF,
            ..FrameHeader::default()
        };
        let mut output = Vec::new();
        encode_present_payload_into(
            &mut output,
            &PresentPayload {
                header,
                scene_bytes: &scene_bytes,
                paint_sink_bytes: &[],
                platform_commands_bytes: &[],
                a11y_bytes: &[],
                effect_commands_bytes: &[],
            },
        );
        output
    };

    // Frame 1 (boundary): executes the deferred resize ONCE at (500, 360) and renders once.
    let base_scene = SceneData::default();
    runner
        .present(&make_frame(1, FrameFlags::FULL_REDRAW, &base_scene))
        .expect("present frame 1");
    assert_eq!(
        *resizes.lock().unwrap(),
        vec![SurfaceSize {
            width: 500,
            height: 360
        }]
    );
    assert_eq!(*renders.lock().unwrap(), 1);

    // Frame 2 (unchanged scene, no FULL_REDRAW, 0 damage rects): skips render completely!
    runner
        .present(&make_frame(2, FrameFlags::empty(), &base_scene))
        .expect("present frame 2 unchanged");
    assert_eq!(
        *renders.lock().unwrap(),
        1,
        "visually unchanged frame must skip renderer.render()"
    );

    // Frame 3 (partial damage rect emitted): MUST render!
    let mut partial_scene = SceneData::default();
    partial_scene.damage_rectangles.push(DamageRect {
        x: 10,
        y: 10,
        width: 40,
        height: 20,
    });
    runner
        .present(&make_frame(
            3,
            FrameFlags::HAS_FRAME_CHANGES,
            &partial_scene,
        ))
        .expect("present frame 3 partial");
    assert_eq!(*renders.lock().unwrap(), 2);

    // Frame 4 & 5: toggling bg+border alpha 0.0 -> 1.0 on a 120x32 rgb(0, 120, 212) quad at (32, 72)
    // (even without FULL_REDRAW or damage rects) must NEVER false-skip rendering!
    let mut quad_scene_alpha_zero = SceneData::default();
    quad_scene_alpha_zero.quads.push(Quad {
        order: 1,
        bounds: [32.0, 72.0, 120.0, 32.0],
        background: [0.0, 120.0 / 255.0, 212.0 / 255.0, 0.0],
        border_color: [0.0, 120.0 / 255.0, 212.0 / 255.0, 0.0],
        ..Quad::default()
    });
    runner
        .present(&make_frame(4, FrameFlags::empty(), &quad_scene_alpha_zero))
        .expect("present frame 4 alpha 0");
    assert_eq!(*renders.lock().unwrap(), 3);

    let mut quad_scene_alpha_one = quad_scene_alpha_zero.clone();
    quad_scene_alpha_one.quads[0].background[3] = 1.0;
    quad_scene_alpha_one.quads[0].border_color[3] = 1.0;
    runner
        .present(&make_frame(5, FrameFlags::empty(), &quad_scene_alpha_one))
        .expect("present frame 5 alpha 1");
    assert_eq!(
        *renders.lock().unwrap(),
        4,
        "alpha 0->1 change must never be false-skipped"
    );

    runner.shutdown();
}

#[test]
fn prev_double_buffered_state_recovers_when_reloaded_session_crashes_before_frame_1() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    reset_reload_for_test();

    let state_file = temp_path("double_buf_state.bin");
    let prev_file = prev_state_file_path(&state_file);

    unsafe {
        env::set_var("CUJU_HEADLESS", "1");
        env::set_var("CUJU_FRAMES", "2");
        env::set_var("CUJU_STATE_FILE", &state_file);
        env::remove_var("CUJU_SCREENSHOT");
    }

    let config_bytes = encode_host_app_config(&HostAppConfig::default());
    let scene_bytes = encode_scene(&SceneData::default());
    let valid_header = FrameHeader {
        frame_id: 1,
        next_frame_delay_ms: FRAME_DELAY_NONE,
        protocol_version: PROTOCOL_VERSION,
        render_mode: RenderMode::GpuScene.as_u32(),
        flags: FrameFlags::HAS_FRAME_CHANGES.bits() | FrameFlags::FULL_REDRAW.bits(),
        clear_color_rgba8: 0x1020_30FF,
        ..FrameHeader::default()
    };
    let mut valid_present = Vec::new();
    encode_present_payload_into(
        &mut valid_present,
        &PresentPayload {
            header: valid_header,
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &[],
            a11y_bytes: &[],
            effect_commands_bytes: &[],
        },
    );

    // Session 1: save user state `"user-precious-state-v1"` on reload exit.
    let session1 = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(session1, 0);
    let snapshot = b"user-precious-state-v1";
    assert_eq!(
        unsafe { cuju_host_save_state(session1, snapshot.as_ptr(), snapshot.len() as u64) },
        0
    );
    assert_eq!(cuju_host_close(session1), 0);
    assert!(state_file.is_file());
    assert!(!prev_file.exists());

    // Session 2: loads state (rotating `state_file` -> `state_file.prev`), then traps/crashes
    // BEFORE presenting Frame 1!
    let session2 = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(session2, 0);
    let length2 = cuju_host_load_state_len(session2);
    assert_eq!(length2, snapshot.len() as u64);
    let mut restored2 = vec![0u8; length2 as usize];
    assert_eq!(
        unsafe { cuju_host_load_state(session2, restored2.as_mut_ptr(), restored2.len() as u64) },
        length2
    );
    assert_eq!(&restored2, snapshot);
    assert!(
        !state_file.exists() && prev_file.is_file(),
        "load_state must rotate state_file to .prev until Frame 1 succeeds"
    );
    // Simulate crash/exit before presenting Frame 1 (close without present or save_state).
    assert_eq!(cuju_host_close(session2), 0);
    assert!(
        prev_file.is_file(),
        ".prev must survive when reloaded session crashes before Frame 1"
    );

    // Session 3: loads state from `.prev`, then fails Frame 1 (`present` fails due to bad protocol
    // version) — `.prev` must STILL survive!
    let session3 = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(session3, 0);
    let length3 = cuju_host_load_state_len(session3);
    assert_eq!(length3, snapshot.len() as u64);
    let mut restored3 = vec![0u8; length3 as usize];
    assert_eq!(
        unsafe { cuju_host_load_state(session3, restored3.as_mut_ptr(), restored3.len() as u64) },
        length3
    );
    assert_eq!(&restored3, snapshot);

    let mut bad_proto_present = Vec::new();
    encode_present_payload_into(
        &mut bad_proto_present,
        &PresentPayload {
            header: FrameHeader {
                protocol_version: PROTOCOL_VERSION + 99,
                ..valid_header
            },
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &[],
            a11y_bytes: &[],
            effect_commands_bytes: &[],
        },
    );
    assert_eq!(
        unsafe {
            cuju_host_present(
                session3,
                bad_proto_present.as_ptr(),
                bad_proto_present.len() as u64,
            )
        },
        CUJU_HOST_ERR
    );
    assert_eq!(cuju_host_close(session3), 0);
    assert!(
        prev_file.is_file(),
        ".prev must remain intact when Frame 1 present fails"
    );

    // Session 4: user fixes the bug -> recovers `"user-precious-state-v1"` from `.prev` and
    // successfully presents Frame 1, which finally removes `.prev`!
    let session4 = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(session4, 0);
    let length4 = cuju_host_load_state_len(session4);
    assert_eq!(length4, snapshot.len() as u64);
    let mut restored4 = vec![0u8; length4 as usize];
    assert_eq!(
        unsafe { cuju_host_load_state(session4, restored4.as_mut_ptr(), restored4.len() as u64) },
        length4
    );
    assert_eq!(&restored4, snapshot);
    assert!(prev_file.is_file());

    let _ = cuju_host_poll_len(session4);
    assert_eq!(
        unsafe {
            cuju_host_present(
                session4,
                valid_present.as_ptr(),
                valid_present.len() as u64,
            )
        },
        0
    );
    assert!(
        !prev_file.exists(),
        ".prev must be removed once Frame 1 presents cleanly"
    );
    assert_eq!(cuju_host_close(session4), 0);

    let _ = fs::remove_file(&state_file);
    let _ = fs::remove_file(&prev_file);
    unsafe {
        env::remove_var("CUJU_HEADLESS");
        env::remove_var("CUJU_FRAMES");
        env::remove_var("CUJU_STATE_FILE");
    }
}

#[test]
fn malformed_effect_batch_and_protocol_mismatch_fail_present_and_panic_poisons_session() {
    let _guard = ENV_LOCK.lock().expect("lock env");
    unsafe {
        env::set_var("CUJU_HEADLESS", "1");
        env::set_var("CUJU_FRAMES", "4");
        env::remove_var("CUJU_STATE_FILE");
        env::remove_var("CUJU_SCREENSHOT");
    }

    // 1. Pre-set `RELOAD_REQUESTED = true` before `cuju_host_open` without `CUJU_STATE_FILE`:
    //    `cuju_host_open` must reset `RELOAD_REQUESTED` AND leave OS SIGTERM handler uninstalled!
    trigger_reload_for_test();
    assert!(is_reload_requested());
    let config_bytes = encode_host_app_config(&HostAppConfig::default());
    let handle = unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(handle, 0);
    assert!(
        !is_reload_requested(),
        "cuju_host_open must clear stale RELOAD_REQUESTED flag"
    );
    #[cfg(unix)]
    assert!(
        !is_sigterm_handler_installed(),
        "standalone session without CUJU_STATE_FILE must not install SIGTERM-as-reload handler"
    );

    // 2. Malformed `effect_commands_bytes` must fail `cuju_host_present` and latch fatal error.
    let _ = cuju_host_poll_len(handle);
    let scene_bytes = encode_scene(&SceneData::default());
    let header = FrameHeader {
        frame_id: 1,
        next_frame_delay_ms: FRAME_DELAY_NONE,
        protocol_version: PROTOCOL_VERSION,
        render_mode: RenderMode::GpuScene.as_u32(),
        flags: FrameFlags::FULL_REDRAW.bits(),
        clear_color_rgba8: 0x0000_00FF,
        ..FrameHeader::default()
    };
    let mut bad_effect_present = Vec::new();
    encode_present_payload_into(
        &mut bad_effect_present,
        &PresentPayload {
            header,
            scene_bytes: &scene_bytes,
            paint_sink_bytes: &[],
            platform_commands_bytes: &[],
            a11y_bytes: &[],
            effect_commands_bytes: b"NOT_CJEF_MAGIC",
        },
    );
    assert_eq!(
        unsafe {
            cuju_host_present(
                handle,
                bad_effect_present.as_ptr(),
                bad_effect_present.len() as u64,
            )
        },
        CUJU_HOST_ERR
    );
    assert_eq!(cuju_host_poll_len(handle), CUJU_HOST_ERR);
    assert_eq!(cuju_host_close(handle), 0);

    // 3. Panic caught across FFI poisons the session for all calls except `cuju_host_close`.
    let poison_handle =
        unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(poison_handle, 0);
    assert_eq!(simulate_session_panic_for_test(poison_handle), CUJU_HOST_ERR);

    let mut scratch = [0u8; 16];
    assert_eq!(cuju_host_poll_len(poison_handle), CUJU_HOST_ERR);
    assert_eq!(
        unsafe { cuju_host_poll_read(poison_handle, scratch.as_mut_ptr(), scratch.len() as u64) },
        CUJU_HOST_ERR
    );
    assert_eq!(cuju_host_load_state_len(poison_handle), CUJU_HOST_ERR);
    assert_eq!(
        unsafe { cuju_host_load_state(poison_handle, scratch.as_mut_ptr(), scratch.len() as u64) },
        CUJU_HOST_ERR
    );
    assert_eq!(
        unsafe { cuju_host_save_state(poison_handle, scratch.as_ptr(), scratch.len() as u64) },
        CUJU_HOST_ERR
    );
    assert_eq!(
        unsafe { cuju_host_present(poison_handle, scratch.as_ptr(), scratch.len() as u64) },
        CUJU_HOST_ERR
    );
    assert_eq!(cuju_host_close(poison_handle), 0);
    assert_eq!(cuju_host_close(poison_handle), CUJU_HOST_ERR);

    // 4. With `CUJU_STATE_FILE` configured, `cuju_host_open` installs the SIGTERM handler.
    let state_file = temp_path("sigterm_state.bin");
    unsafe {
        env::set_var("CUJU_STATE_FILE", &state_file);
    }
    let reload_handle =
        unsafe { cuju_host_open(config_bytes.as_ptr(), config_bytes.len() as u64) };
    assert_ne!(reload_handle, 0);
    #[cfg(unix)]
    assert!(
        is_sigterm_handler_installed(),
        "hot-reload session with CUJU_STATE_FILE must install SIGTERM handler"
    );
    assert_eq!(cuju_host_close(reload_handle), 0);

    unsafe {
        env::remove_var("CUJU_HEADLESS");
        env::remove_var("CUJU_FRAMES");
        env::remove_var("CUJU_STATE_FILE");
    }
}
