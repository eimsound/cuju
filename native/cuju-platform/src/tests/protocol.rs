//! Input, paint, platform command, and accessibility stream codec tests.

use crate::*;

#[test]
fn input_event_all_variants_roundtrip_and_reject_malformed() {
    let events = vec![
        InputEvent::PointerMove {
            x: 10.5,
            y: 22.25,
            modifiers: 3,
        },
        InputEvent::PointerDown {
            x: 100.0,
            y: 200.0,
            button: 1,
            click_count: 2,
            modifiers: 1,
        },
        InputEvent::PointerUp {
            x: 100.0,
            y: 200.0,
            button: 1,
            modifiers: 0,
        },
        InputEvent::PointerLeave,
        InputEvent::PointerCancel,
        InputEvent::Scroll {
            x: 50.0,
            y: 60.0,
            dx: -1.5,
            dy: 12.0,
            modifiers: 4,
        },
        InputEvent::KeyDown {
            key_code: 65,
            modifiers: 2,
            repeat: true,
        },
        InputEvent::KeyUp {
            key_code: 65,
            modifiers: 0,
        },
        InputEvent::TextInput {
            text: String::from("你好 Cuju 🦀"),
        },
        InputEvent::ImePreedit {
            cursor_start: 2,
            cursor_end: 5,
            text: String::from("nihao"),
        },
        InputEvent::Resize {
            width_pixels: 1920,
            height_pixels: 1080,
            scale: 1.25,
        },
        InputEvent::Focus { focused: true },
        InputEvent::Appearance {
            dark: true,
            high_contrast: false,
            reduced_motion: true,
            accent_rgba8: 0x3584_E4FF,
        },
        InputEvent::ClipboardData {
            text: String::from("pasted text"),
        },
        InputEvent::NativeTextFieldEvent {
            field_id: 42,
            kind: 1,
            selection_start: 0,
            selection_end: 4,
            text: String::from("edit"),
        },
        InputEvent::Tick {
            timestamp_milliseconds: 123_456_789,
        },
        InputEvent::A11yAction {
            node_id: 77,
            action: 3,
            value: String::from("50%"),
        },
        InputEvent::CloseRequested,
        InputEvent::FileDialogResult {
            request_id: 9,
            accepted: true,
            path: String::from("/tmp/demo.png"),
        },
        InputEvent::ImageDecoded {
            request_id: 10,
            bitmap_id: 88,
            width: 256,
            height: 256,
            ok: true,
        },
        InputEvent::FontMetrics(MonoAdvances {
            regular: 500,
            regular_wide: 1000,
            bold: 510,
            bold_wide: 1010,
            emoji: 1245,
        }),
        InputEvent::BoldAdvances(vec![260, 591]),
        InputEvent::RegularAdvances(vec![260, 550]),
        InputEvent::ImeDeleteSurrounding {
            before_bytes: 6,
            after_bytes: 3,
        },
    ];

    let encoded = encode_input_events(&events);
    let decoded = decode_input_events(&encoded).expect("input decode must succeed");
    assert_eq!(decoded, events);

    // Exact wire encoding check for ImeDeleteSurrounding (opcode = 24, len = 8, [before_bytes LE][after_bytes LE])
    let delete_wire = encode_input_events(&[InputEvent::ImeDeleteSurrounding {
        before_bytes: 0x0102_0304,
        after_bytes: 0x0506_0708,
    }]);
    assert_eq!(
        delete_wire,
        vec![
            24, 0, 8, 0, 0, 0, // TLV header: op=24, flags=0, payload_len=8
            0x04, 0x03, 0x02, 0x01, // before_bytes u32 LE
            0x08, 0x07, 0x06, 0x05, // after_bytes u32 LE
        ]
    );
    assert_eq!(
        decode_input_events(&[24, 0, 4, 0, 0, 0, 1, 0, 0, 0]),
        Err(CodecError::InvalidPayloadLength {
            stream: "InputEvent",
            opcode: 24,
            expected: 8,
            actual: 4,
        })
    );

    // Unknown opcode
    let mut bad_opcode = encoded.clone();
    bad_opcode[0] = 99;
    assert_eq!(
        decode_input_events(&bad_opcode),
        Err(CodecError::UnknownOpcode {
            stream: "InputEvent",
            opcode: 99
        })
    );

    // Truncated header
    assert!(matches!(
        decode_input_events(&[1, 0, 4]),
        Err(CodecError::UnexpectedEof {
            needed: 6,
            remaining: 3
        })
    ));

    // Invalid UTF-8 in TextInput
    let mut bad_utf8 = encode_input_events(&[InputEvent::TextInput {
        text: String::from("ok"),
    }]);
    let last = bad_utf8.len() - 1;
    bad_utf8[last] = 0xFF;
    assert_eq!(
        decode_input_events(&bad_utf8),
        Err(CodecError::InvalidUtf8 {
            stream: "InputEvent",
            opcode: 9
        })
    );
}

#[test]
fn paint_ops_all_variants_roundtrip_and_reject_malformed() {
    let operations = vec![
        PaintOp::Reset,
        PaintOp::FrameClear {
            rgba8: 0x1122_33FF,
            scale: 2.0,
            width_pixels: 1600,
            height_pixels: 900,
        },
        PaintOp::BeginNode {
            node_id: 1,
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0,
            test_id: String::from("root.panel"),
        },
        PaintOp::FillQuad {
            bounds: [0.0, 0.0, 300.0, 200.0],
            background: [0.2, 0.2, 0.2, 1.0],
            border_color: [0.8, 0.8, 0.8, 1.0],
            border_widths: [1.0, 1.0, 1.0, 1.0],
            radii: [8.0, 8.0, 8.0, 8.0],
        },
        PaintOp::DrawShadow {
            bounds: [0.0, 0.0, 300.0, 200.0],
            radii: [8.0; 4],
            offset: [0.0, 4.0],
            sigma: 10.0,
            spread: 1.0,
            color: [0.0, 0.0, 0.0, 0.3],
            inset: false,
        },
        PaintOp::DrawUnderline {
            bounds: [12.0, 50.0, 120.0, 3.0],
            color: [1.0, 0.0, 0.0, 1.0],
            thickness: 1.5,
            wavy: true,
        },
        PaintOp::PushClip {
            bounds: [4.0, 4.0, 292.0, 192.0],
            radii: [6.0; 4],
        },
        PaintOp::PushLayer {
            opacity: 0.75,
            bounds: [4.0, 4.0, 292.0, 192.0],
            radii: [6.0; 4],
            blur_sigma: 4.0,
        },
        PaintOp::PushTransform {
            scale: 1.25,
            translate_x: 5.0,
            translate_y: -3.0,
            pivot_x: 150.0,
            pivot_y: 100.0,
        },
        PaintOp::DrawGlyphSpan {
            x: 16.0,
            y: 36.0,
            font_id: 2,
            size: 16.0,
            color_rgba8: 0xFFFF_FFFF,
            span_flags: 1,
            text: String::from("ABC"),
            advances: vec![10.0, 10.5, 11.0],
        },
        PaintOp::DefinePath {
            path_id: 5,
            fill_rule: 1,
            viewbox: [0.0, 0.0, 24.0, 24.0],
            svg: String::from("M0 0 L24 24 Z"),
        },
        PaintOp::DrawPath {
            path_id: 5,
            bounds: [10.0, 60.0, 24.0, 24.0],
            is_stroke: true,
            stroke_width: 2.0,
            color_rgba8: 0x00FF_AAFF,
        },
        PaintOp::DrawImage {
            bitmap_id: 11,
            source: [0.0, 0.0, 64.0, 64.0],
            destination: [40.0, 60.0, 64.0, 64.0],
            radii: [4.0; 4],
            tint_rgba8: 0xFFFF_FFFF,
            nearest: true,
        },
        PaintOp::PlaceTextField {
            field_id: 99,
            bounds: [16.0, 130.0, 240.0, 32.0],
            field_flags: 0x05,
            selection_start: 1,
            selection_end: 3,
            font_size: 14.0,
            text_color_rgba8: 0xEEEE_EEFF,
            text: String::from("hello"),
        },
        PaintOp::PopTransform,
        PaintOp::PopLayer,
        PaintOp::PopClip,
        PaintOp::RetainNode {
            node_id: 2,
            x: 0.0,
            y: 210.0,
        },
        PaintOp::DropNode { node_id: 3 },
        PaintOp::ReleaseBitmap { bitmap_id: 11 },
        PaintOp::EndNode,
    ];

    let encoded = encode_paint_ops(&operations);
    let decoded = decode_paint_ops(&encoded).expect("paint ops decode must succeed");
    assert_eq!(decoded, operations);

    // Wrong payload length on fixed record (Reset expects 0 bytes, give 2)
    assert_eq!(
        decode_paint_ops(&[1, 0, 2, 0, 0, 0, 0xAA, 0xBB]),
        Err(CodecError::InvalidPayloadLength {
            stream: "PaintOp",
            opcode: 1,
            expected: 0,
            actual: 2
        })
    );

    // Forged advance_count inside DrawGlyphSpan must be caught cleanly
    let mut bad_glyph = encode_paint_ops(&[PaintOp::DrawGlyphSpan {
        x: 0.0,
        y: 0.0,
        font_id: 0,
        size: 12.0,
        color_rgba8: 0xFFFF_FFFF,
        span_flags: 0,
        text: String::from("a"),
        advances: vec![8.0],
    }]);
    let advance_count_position = bad_glyph.len() - 8;
    bad_glyph[advance_count_position..advance_count_position + 4]
        .copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode_paint_ops(&bad_glyph),
        Err(CodecError::UnexpectedEof { .. } | CodecError::LengthOverflow { .. })
    ));
}

#[test]
fn platform_cmds_and_a11y_diff_roundtrip_and_reject_malformed() {
    let commands = vec![
        PlatformCmd::SetCursor {
            shape: CursorShape::Pointer.as_u32(),
        },
        PlatformCmd::SetTitle {
            title: String::from("Cuju Gallery"),
        },
        PlatformCmd::SetClipboard {
            text: String::from("copied"),
        },
        PlatformCmd::RequestClipboard,
        PlatformCmd::SetImeEnabled {
            enabled: true,
            x: 12.0,
            y: 34.0,
            width: 2.0,
            height: 18.0,
        },
        PlatformCmd::OpenPopup {
            popup_id: 55,
            anchor: [10.0, 20.0, 80.0, 24.0],
            width: 180.0,
            height: 240.0,
            placement: 0,
        },
        PlatformCmd::ClosePopup { popup_id: 55 },
        PlatformCmd::WindowAction {
            action: WindowActionKind::BeginResize as u32,
            edge_flags: 0b0101,
        },
        PlatformCmd::OpenFileDialog {
            request_id: 7,
            mode: 1,
            title: String::from("Open Image"),
        },
        PlatformCmd::RequestImageDecode {
            request_id: 8,
            kind: ImageDecodeKind::Raster.as_u32(),
            width_pixels: 64,
            height_pixels: 64,
            data: vec![0x89, b'P', b'N', b'G'],
        },
        PlatformCmd::SetWindowMaterial {
            material: WindowMaterial::Blur.as_u32(),
            blur_radius: 24.0,
        },
        PlatformCmd::SetFontConfig {
            family: String::from("Inter"),
            monospace_family: String::from("JetBrains Mono"),
        },
        PlatformCmd::SetFontConfig {
            family: String::new(),
            monospace_family: String::new(),
        },
        PlatformCmd::ReleaseBitmap { bitmap_id: 9 },
    ];

    let encoded_commands = encode_platform_cmds(&commands);
    let decoded_commands =
        decode_platform_cmds(&encoded_commands).expect("platform cmds decode must succeed");
    assert_eq!(decoded_commands, commands);
    assert_eq!(
        decode_platform_cmds(&[14, 0, 0, 0, 0, 0]),
        Err(CodecError::UnknownOpcode {
            stream: "PlatformCmd",
            opcode: 14
        })
    );

    let a11y_operations = vec![
        A11yDiffOp::SetRoot {
            root_id: 1,
            focus_id: 2,
        },
        A11yDiffOp::UpsertNode {
            node_id: 2,
            parent_id: 1,
            role: 4,
            flags: 0x03,
            bounds: [10.0, 20.0, 120.0, 36.0],
            children: vec![3, 4],
            label: String::from("Increment"),
            value: String::from("5"),
        },
        A11yDiffOp::RemoveNode { node_id: 99 },
        A11yDiffOp::SetFocus { node_id: 2 },
    ];

    let encoded_a11y = encode_a11y_diff(&a11y_operations);
    let decoded_a11y = decode_a11y_diff(&encoded_a11y).expect("a11y decode must succeed");
    assert_eq!(decoded_a11y, a11y_operations);
    assert_eq!(
        decode_a11y_diff(&[0, 0, 0, 0, 0, 0]),
        Err(CodecError::UnknownOpcode {
            stream: "A11yDiffOp",
            opcode: 0
        })
    );
}

#[test]
fn host_app_config_and_frame_payload_codecs_roundtrip_and_reject_malformed() {
    let config = HostAppConfig {
        title: String::from("Platform Host Test"),
        app_id: String::from("org.cuju.platform_host"),
        width: 1024,
        height: 768,
        minimum_width: 320,
        minimum_height: 240,
        dark_mode: Some(true),
        title_bar: TitleBarStyle::Custom,
    };
    let encoded_config = encode_host_app_config(&config);
    assert_eq!(decode_host_app_config(&encoded_config), Ok(config));
    assert_eq!(decode_host_app_config(&[]), Ok(HostAppConfig::default()));
    assert!(matches!(
        decode_host_app_config(&encoded_config[..16]),
        Err(CodecError::UnexpectedEof {
            needed: 32,
            remaining: 16
        })
    ));

    let mut bad_magic = encoded_config.clone();
    bad_magic[0..4].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
    assert_eq!(
        decode_host_app_config(&bad_magic),
        Err(CodecError::InvalidMagic {
            expected: CUJU_HOST_CONFIG_MAGIC,
            actual: 0xDEAD_BEEF,
        })
    );

    let mut trailing_config = encoded_config.clone();
    trailing_config.push(0x99);
    assert_eq!(
        decode_host_app_config(&trailing_config),
        Err(CodecError::TrailingBytes { count: 1 })
    );

    let header = FrameHeader {
        frame_id: 7,
        next_frame_delay_ms: 16,
        protocol_version: PROTOCOL_VERSION,
        render_mode: RenderMode::GpuScene.as_u32(),
        flags: FrameFlags::HAS_FRAME_CHANGES.bits() | FrameFlags::FULL_REDRAW.bits(),
        clear_color_rgba8: 0x1122_33FF,
        clip_count: 1,
        quad_count: 2,
        shadow_count: 3,
        underline_count: 4,
        mono_sprite_count: 5,
        poly_sprite_count: 6,
        layer_count: 7,
        path_fill_count: 8,
    };
    let mut header_bytes = Vec::new();
    write_frame_header(&mut header_bytes, &header);
    assert_eq!(header_bytes.len(), 64);
    assert_eq!(read_frame_header(&header_bytes), Ok((header, &[][..])));
    assert!(matches!(
        read_frame_header(&header_bytes[..12]),
        Err(CodecError::UnexpectedEof { .. })
    ));

    let mut poll_bytes = Vec::new();
    encode_poll_payload_into(&mut poll_bytes, &header, b"inputs", b"effects");
    assert_eq!(
        decode_poll_payload(&poll_bytes),
        Ok(PollPayload {
            header,
            input_events_bytes: b"inputs",
            effect_events_bytes: b"effects",
        })
    );
    poll_bytes.push(0xFF);
    assert_eq!(
        decode_poll_payload(&poll_bytes),
        Err(CodecError::TrailingBytes { count: 1 })
    );

    let present_payload = PresentPayload {
        header,
        scene_bytes: b"scene",
        paint_sink_bytes: b"paint",
        platform_commands_bytes: b"platform",
        a11y_bytes: b"a11y",
        effect_commands_bytes: b"effects",
    };
    let mut present_bytes = Vec::new();
    encode_present_payload_into(&mut present_bytes, &present_payload);
    assert_eq!(decode_present_payload(&present_bytes), Ok(present_payload));
    present_bytes.push(0xAA);
    assert_eq!(
        decode_present_payload(&present_bytes),
        Err(CodecError::TrailingBytes { count: 1 })
    );
}
