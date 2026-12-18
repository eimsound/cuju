//! Effect batch codec, shortcut normalization, and asset ID tests.

use crate::effect::asset::asset_id_from_path;
use crate::effect::command::{
    EFFECT_OP_DELAY, EFFECT_OP_OPEN_URL, EFFECT_OP_OPEN_WINDOW, EffectCmd, decode_effect_batch,
    encode_effect_batch,
};
use crate::effect::event::{
    EFFECT_EVT_OP_TIMER_FIRED, EffectEvent, decode_effect_event_batch, encode_effect_event_batch,
    split_dropped_paths,
};
use crate::effect::notification::{
    NotificationAction, NotificationChange, NotificationCmd, NotificationSpec, NotificationUrgency,
    decode_notification_cmd, encode_notification_cmd,
};
use crate::effect::shortcut::{
    SHORTCUT_PRIMARY, SHORTCUT_SHIFT, ShortcutPlatformKind, normalize_primary_shortcut,
    shortcut_matches,
};
use crate::effect::url::{MAX_OPEN_URL_LENGTH, validate_open_url};
use crate::effect::wire::{
    EFFECT_BATCH_CMD, EFFECT_BATCH_EVENT, EFFECT_WIRE_HEADER_BYTES, EFFECT_WIRE_MAGIC,
    EFFECT_WIRE_VERSION, push_u32, push_u64, write_record,
};
use crate::protocol::CodecError;
use crate::types::KeyModifiers;

#[test]
fn effect_cmd_all_11_variants_roundtrip_and_wire_layout() {
    let commands = vec![
        EffectCmd::Delay {
            task_id: 1,
            delay_milliseconds: 250,
        },
        EffectCmd::HttpRequest {
            task_id: 2,
            method: String::from("POST"),
            url: String::from("https://example.invalid/api"),
            headers: String::from("Content-Type: application/json"),
            body: b"{\"hello\":\"cuju\"}".to_vec(),
        },
        EffectCmd::ReadFile {
            task_id: 3,
            path: String::from("/tmp/demo.txt"),
        },
        EffectCmd::WriteFile {
            task_id: 4,
            path: String::from("/tmp/out.bin"),
            data: vec![0xDE, 0xAD, 0xBE, 0xEF],
        },
        EffectCmd::OpenUrl {
            task_id: 5,
            url: String::from("https://cleverlang.org"),
        },
        EffectCmd::StorageGet {
            task_id: 6,
            key: String::from("theme.mode"),
        },
        EffectCmd::StorageSet {
            task_id: 7,
            key: String::from("theme.mode"),
            value: b"dark".to_vec(),
        },
        EffectCmd::StorageRemove {
            task_id: 8,
            key: String::from("theme.old"),
        },
        EffectCmd::CancelTask {
            task_id: 9,
            target_task_id: 1,
        },
        EffectCmd::OpenWindow {
            task_id: 10,
            window_id: 2,
            parent_window_id: 1,
            width_pixels: 640,
            height_pixels: 480,
            modal: true,
            title: String::from("Settings"),
        },
        EffectCmd::CloseWindow {
            task_id: 11,
            window_id: 2,
        },
    ];

    let encoded = encode_effect_batch(&commands);
    // Verify exact 16-byte header matching `src/app/effect/codec.clvr`
    assert_eq!(&encoded[0..4], &EFFECT_WIRE_MAGIC.to_le_bytes());
    assert_eq!(&encoded[4..8], &EFFECT_WIRE_VERSION.to_le_bytes());
    assert_eq!(&encoded[8..12], &EFFECT_BATCH_CMD.to_le_bytes());
    assert_eq!(&encoded[12..16], &11u32.to_le_bytes());

    // First record is Delay: op=1, flags=0, payload_len=16, task_id=1, delay_ms=250
    assert_eq!(encoded[16], EFFECT_OP_DELAY);
    assert_eq!(encoded[17], 0);
    assert_eq!(&encoded[18..22], &16u32.to_le_bytes());
    assert_eq!(&encoded[22..30], &1u64.to_le_bytes());
    assert_eq!(&encoded[30..38], &250u64.to_le_bytes());

    let decoded = decode_effect_batch(&encoded).expect("decode all 11 EffectCmds");
    assert_eq!(decoded, commands);

    // OpenWindow modal=false must roundtrip with flags=0
    let non_modal = vec![EffectCmd::OpenWindow {
        task_id: 12,
        window_id: 3,
        parent_window_id: 0,
        width_pixels: 800,
        height_pixels: 600,
        modal: false,
        title: String::from("Inspector"),
    }];
    let encoded_non_modal = encode_effect_batch(&non_modal);
    assert_eq!(encoded_non_modal[16], EFFECT_OP_OPEN_WINDOW);
    assert_eq!(encoded_non_modal[17], 0);
    assert_eq!(decode_effect_batch(&encoded_non_modal).unwrap(), non_modal);

    // Empty batch roundtrips cleanly
    let empty = encode_effect_batch(&[]);
    assert_eq!(empty.len(), EFFECT_WIRE_HEADER_BYTES);
    assert_eq!(
        decode_effect_batch(&empty).unwrap(),
        Vec::<EffectCmd>::new()
    );
}

#[test]
fn effect_event_all_8_variants_roundtrip_and_dropped_paths() {
    let events = vec![
        EffectEvent::TimerFired { task_id: 1 },
        EffectEvent::HttpResponse {
            task_id: 2,
            status_code: 200,
            body: b"{\"ok\":true}".to_vec(),
        },
        EffectEvent::FileData {
            task_id: 3,
            data: vec![1, 2, 3, 4],
        },
        EffectEvent::StorageValue {
            task_id: 4,
            found: true,
            key: String::from("theme.mode"),
            value: b"dark".to_vec(),
        },
        EffectEvent::StorageValue {
            task_id: 5,
            found: false,
            key: String::from("missing"),
            value: Vec::new(),
        },
        EffectEvent::TaskOk { task_id: 6 },
        EffectEvent::TaskError {
            task_id: 7,
            error_code: 504,
            message: String::from("timeout"),
        },
        EffectEvent::FilesDropped {
            task_id: 0,
            paths: String::from("/a/one.png\n/b/two.svg\r\n"),
        },
        EffectEvent::UrlNavigated {
            task_id: 0,
            url_path: String::from("/items/42?tab=info"),
        },
    ];

    let encoded = encode_effect_event_batch(&events);
    assert_eq!(&encoded[0..4], &EFFECT_WIRE_MAGIC.to_le_bytes());
    assert_eq!(&encoded[4..8], &EFFECT_WIRE_VERSION.to_le_bytes());
    assert_eq!(&encoded[8..12], &EFFECT_BATCH_EVENT.to_le_bytes());
    assert_eq!(&encoded[12..16], &9u32.to_le_bytes());

    let decoded = decode_effect_event_batch(&encoded).expect("decode all 8 EffectEvents");
    assert_eq!(decoded, events);

    if let EffectEvent::FilesDropped { ref paths, .. } = decoded[7] {
        assert_eq!(
            split_dropped_paths(paths),
            vec![String::from("/a/one.png"), String::from("/b/two.svg")]
        );
    } else {
        panic!("expected FilesDropped");
    }
    assert!(split_dropped_paths("").is_empty());
    assert!(split_dropped_paths("\n\r\n\n").is_empty());
    assert_eq!(
        split_dropped_paths("\n/x/a.txt\r\n\n/y.bin\n"),
        vec![String::from("/x/a.txt"), String::from("/y.bin")]
    );
}

#[test]
fn effect_codec_rejects_malformed_oom_unknown_utf8_and_trailing_bytes() {
    let valid_command = encode_effect_batch(&[EffectCmd::OpenUrl {
        task_id: 1,
        url: String::from("https://cuju.dev"),
    }]);
    let valid_event = encode_effect_event_batch(&[EffectEvent::TaskOk { task_id: 1 }]);

    assert_rejects_bad_batch_header(&valid_command, &valid_event);
    assert_rejects_forged_count_and_bad_length(&valid_command, &valid_event);
    assert_rejects_bad_records(&valid_command);
}

fn assert_rejects_bad_batch_header(valid_command: &[u8], valid_event: &[u8]) {
    // Empty / truncated header
    assert!(matches!(
        decode_effect_batch(&[]),
        Err(CodecError::UnexpectedEof {
            needed: 16,
            remaining: 0
        })
    ));
    assert!(matches!(
        decode_effect_event_batch(&valid_event[..8]),
        Err(CodecError::UnexpectedEof { .. })
    ));

    // Wrong magic / version / batch tag
    let mut bad_magic = valid_command.to_vec();
    bad_magic[0..4].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
    assert!(matches!(
        decode_effect_batch(&bad_magic),
        Err(CodecError::InvalidMagic { .. })
    ));

    let mut bad_version = valid_command.to_vec();
    bad_version[4..8].copy_from_slice(&2u32.to_le_bytes());
    assert!(matches!(
        decode_effect_batch(&bad_version),
        Err(CodecError::UnsupportedVersion {
            expected: 1,
            actual: 2
        })
    ));

    assert_eq!(
        decode_effect_batch(valid_event),
        Err(CodecError::InvalidBatchTag {
            expected: EFFECT_BATCH_CMD,
            actual: EFFECT_BATCH_EVENT
        })
    );
    assert_eq!(
        decode_effect_event_batch(valid_command),
        Err(CodecError::InvalidBatchTag {
            expected: EFFECT_BATCH_EVENT,
            actual: EFFECT_BATCH_CMD
        })
    );
}

fn assert_rejects_forged_count_and_bad_length(valid_command: &[u8], valid_event: &[u8]) {
    // OOM forged count (> EFFECT_MAX_BATCH_ITEMS and > rem / MIN_RECORD_BYTES)
    let mut out_of_memory_maximum = Vec::new();
    push_u32(&mut out_of_memory_maximum, EFFECT_WIRE_MAGIC);
    push_u32(&mut out_of_memory_maximum, EFFECT_WIRE_VERSION);
    push_u32(&mut out_of_memory_maximum, EFFECT_BATCH_CMD);
    push_u32(&mut out_of_memory_maximum, u32::MAX);
    assert_eq!(
        decode_effect_batch(&out_of_memory_maximum),
        Err(CodecError::LengthOverflow {
            stream: "EffectCmd"
        })
    );

    let mut out_of_memory_remaining = Vec::new();
    push_u32(&mut out_of_memory_remaining, EFFECT_WIRE_MAGIC);
    push_u32(&mut out_of_memory_remaining, EFFECT_WIRE_VERSION);
    push_u32(&mut out_of_memory_remaining, EFFECT_BATCH_EVENT);
    push_u32(&mut out_of_memory_remaining, 500);
    assert!(matches!(
        decode_effect_event_batch(&out_of_memory_remaining),
        Err(CodecError::UnexpectedEof { .. })
    ));

    // Truncated record payload
    assert!(matches!(
        decode_effect_batch(&valid_command[..valid_command.len() - 3]),
        Err(CodecError::UnexpectedEof { .. })
    ));

    // Trailing bytes after batch
    let mut trailing_command = valid_command.to_vec();
    trailing_command.push(0xFF);
    assert_eq!(
        decode_effect_batch(&trailing_command),
        Err(CodecError::TrailingBytes { count: 1 })
    );

    let mut trailing_event = valid_event.to_vec();
    trailing_event.extend_from_slice(&[1, 2]);
    assert_eq!(
        decode_effect_event_batch(&trailing_event),
        Err(CodecError::TrailingBytes { count: 2 })
    );
}

fn assert_rejects_bad_records(valid_command: &[u8]) {
    // Unknown opcodes
    let mut bad_command_opcode = Vec::new();
    push_u32(&mut bad_command_opcode, EFFECT_WIRE_MAGIC);
    push_u32(&mut bad_command_opcode, EFFECT_WIRE_VERSION);
    push_u32(&mut bad_command_opcode, EFFECT_BATCH_CMD);
    push_u32(&mut bad_command_opcode, 1);
    write_record(&mut bad_command_opcode, 99, 0, |payload| {
        push_u64(payload, 1)
    });
    assert_eq!(
        decode_effect_batch(&bad_command_opcode),
        Err(CodecError::UnknownOpcode {
            stream: "EffectCmd",
            opcode: 99
        })
    );

    let mut bad_event_opcode = Vec::new();
    push_u32(&mut bad_event_opcode, EFFECT_WIRE_MAGIC);
    push_u32(&mut bad_event_opcode, EFFECT_WIRE_VERSION);
    push_u32(&mut bad_event_opcode, EFFECT_BATCH_EVENT);
    push_u32(&mut bad_event_opcode, 1);
    write_record(&mut bad_event_opcode, 42, 0, |payload| push_u64(payload, 1));
    assert_eq!(
        decode_effect_event_batch(&bad_event_opcode),
        Err(CodecError::UnknownOpcode {
            stream: "EffectEvent",
            opcode: 42
        })
    );

    // Invalid UTF-8 in string payload
    let mut bad_utf8 = valid_command.to_vec();
    let last = bad_utf8.len() - 1;
    bad_utf8[last] = 0xFF;
    assert_eq!(
        decode_effect_batch(&bad_utf8),
        Err(CodecError::InvalidUtf8 {
            stream: "EffectCmd",
            opcode: EFFECT_OP_OPEN_URL
        })
    );

    // Extra unread byte inside a record payload
    let mut extra_in_record = Vec::new();
    push_u32(&mut extra_in_record, EFFECT_WIRE_MAGIC);
    push_u32(&mut extra_in_record, EFFECT_WIRE_VERSION);
    push_u32(&mut extra_in_record, EFFECT_BATCH_EVENT);
    push_u32(&mut extra_in_record, 1);
    write_record(
        &mut extra_in_record,
        EFFECT_EVT_OP_TIMER_FIRED,
        0,
        |payload| {
            push_u64(payload, 7);
            payload.push(0xAA);
        },
    );
    assert_eq!(
        decode_effect_event_batch(&extra_in_record),
        Err(CodecError::InvalidPayloadLength {
            stream: "EffectEvent",
            opcode: EFFECT_EVT_OP_TIMER_FIRED,
            expected: 8,
            actual: 9
        })
    );
}

#[test]
fn primary_shortcut_normalization_matches_platform_ext_contract() {
    assert_eq!(
        normalize_primary_shortcut(SHORTCUT_PRIMARY, ShortcutPlatformKind::MacOS),
        KeyModifiers::META
    );
    assert_eq!(
        normalize_primary_shortcut(SHORTCUT_PRIMARY, ShortcutPlatformKind::Linux),
        KeyModifiers::CONTROL
    );
    assert_eq!(
        normalize_primary_shortcut(SHORTCUT_PRIMARY, ShortcutPlatformKind::Windows),
        KeyModifiers::CONTROL
    );
    assert_eq!(
        normalize_primary_shortcut(SHORTCUT_PRIMARY, ShortcutPlatformKind::Web),
        KeyModifiers::CONTROL
    );
    assert_eq!(
        normalize_primary_shortcut(
            SHORTCUT_PRIMARY | SHORTCUT_SHIFT,
            ShortcutPlatformKind::MacOS
        ),
        KeyModifiers::META | KeyModifiers::SHIFT
    );

    // Ignores lock modifiers (CapsLock / NumLock)
    assert!(shortcut_matches(
        80,
        SHORTCUT_PRIMARY | SHORTCUT_SHIFT,
        80,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT | KeyModifiers::CAPS_LOCK,
        ShortcutPlatformKind::Linux
    ));
    assert!(!shortcut_matches(
        80,
        SHORTCUT_PRIMARY | SHORTCUT_SHIFT,
        80,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ShortcutPlatformKind::MacOS
    ));
    assert!(shortcut_matches(
        80,
        SHORTCUT_PRIMARY | SHORTCUT_SHIFT,
        80,
        KeyModifiers::META | KeyModifiers::SHIFT | KeyModifiers::NUM_LOCK,
        ShortcutPlatformKind::MacOS
    ));
    // key_code 0 never matches
    assert!(!shortcut_matches(
        0,
        0,
        0,
        KeyModifiers::empty(),
        ShortcutPlatformKind::Linux
    ));
}

#[test]
fn asset_id_from_path_matches_clever_platform_ext_exactly() {
    // Exact values verified against `src/app/platform/assets.clvr::assetIdFromPath`.
    assert_eq!(asset_id_from_path(""), 1_918_678_769);
    assert_eq!(asset_id_from_path("icons/logo.svg"), 4_158_276_011);
    assert_eq!(asset_id_from_path("fonts/inter.ttf"), 1_988_791_390);
    assert_eq!(asset_id_from_path("textures/hero.png"), 3_954_640_980);
}

#[test]
fn fnv1a64_and_asset_kind_from_logical_path_cover_edge_cases() {
    use crate::effect::asset::{AssetKind, fnv1a64};

    assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    let binary = [0u8, 0xffu8, 0x80u8, 0x7fu8];
    let expected_binary = binary.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    assert_eq!(fnv1a64(&binary), expected_binary);

    for path in ["a.png", "A.JPG", "dir/x.JpEg", "a.webp", "a.GIF", ".bmp"] {
        assert_eq!(
            AssetKind::from_logical_path(path),
            AssetKind::Image,
            "path={path}"
        );
    }
    for path in ["icons/logo.svg", "icons/logo.SVGZ"] {
        assert_eq!(
            AssetKind::from_logical_path(path),
            AssetKind::Svg,
            "path={path}"
        );
    }
    for path in ["f.ttf", "f.OTF", "f.ttc", "f.woff", "f.WOFF2"] {
        assert_eq!(
            AssetKind::from_logical_path(path),
            AssetKind::Font,
            "path={path}"
        );
    }
    for path in ["", "no_ext", "trailing.", "a.png/noext", "data/config.json"] {
        assert_eq!(
            AssetKind::from_logical_path(path),
            AssetKind::Raw,
            "path={path}"
        );
    }
}

#[test]
fn shortcut_const_fn_matches_clever_ffi_exhaustively() {
    use crate::clever_ffi::{normalize_primary_shortcut_clever, shortcut_matches_clever};

    let platforms = [
        ShortcutPlatformKind::Linux,
        ShortcutPlatformKind::MacOS,
        ShortcutPlatformKind::Windows,
        ShortcutPlatformKind::Web,
    ];
    for platform in platforms {
        let platform_code = platform as u32;
        for abstract_modifiers in 0u32..32u32 {
            let rust_normalized = normalize_primary_shortcut(abstract_modifiers, platform).bits();
            let clever_normalized =
                normalize_primary_shortcut_clever(abstract_modifiers, platform_code);
            assert_eq!(
                rust_normalized, clever_normalized,
                "normalize mismatch for mods={abstract_modifiers} platform={platform:?}"
            );

            for event_modifiers_raw in [
                0u32,
                rust_normalized,
                rust_normalized | KeyModifiers::CAPS_LOCK.bits(),
                rust_normalized | KeyModifiers::NUM_LOCK.bits(),
                rust_normalized | KeyModifiers::CAPS_LOCK.bits() | KeyModifiers::NUM_LOCK.bits(),
                KeyModifiers::CONTROL.bits() | KeyModifiers::SHIFT.bits(),
                KeyModifiers::META.bits() | KeyModifiers::SHIFT.bits(),
            ] {
                let event_modifiers = KeyModifiers::from_bits_truncate(event_modifiers_raw);
                for (chord_key, event_key) in [(0u32, 0u32), (80u32, 80u32), (80u32, 81u32)] {
                    let rust_match = shortcut_matches(
                        chord_key,
                        abstract_modifiers,
                        event_key,
                        event_modifiers,
                        platform,
                    );
                    let clever_match = shortcut_matches_clever(
                        chord_key,
                        abstract_modifiers,
                        event_key,
                        event_modifiers.bits(),
                        platform_code,
                    );
                    assert_eq!(
                        rust_match, clever_match,
                        "match mismatch chord={chord_key} event={event_key} mods={abstract_modifiers} ev_mods={event_modifiers_raw} platform={platform:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn effect_codec_returns_unknown_opcode_before_reading_short_payload() {
    // Unknown command opcode with 0-byte and 4-byte payload (< 8-byte task_id)
    for payload in [&[][..], &[1, 2, 3, 4][..]] {
        let mut command_buffer = Vec::new();
        push_u32(&mut command_buffer, EFFECT_WIRE_MAGIC);
        push_u32(&mut command_buffer, EFFECT_WIRE_VERSION);
        push_u32(&mut command_buffer, EFFECT_BATCH_CMD);
        push_u32(&mut command_buffer, 1);
        write_record(&mut command_buffer, 77, 0, |record_payload| {
            record_payload.extend_from_slice(payload)
        });
        assert_eq!(
            decode_effect_batch(&command_buffer),
            Err(CodecError::UnknownOpcode {
                stream: "EffectCmd",
                opcode: 77
            })
        );

        let mut event_buffer = Vec::new();
        push_u32(&mut event_buffer, EFFECT_WIRE_MAGIC);
        push_u32(&mut event_buffer, EFFECT_WIRE_VERSION);
        push_u32(&mut event_buffer, EFFECT_BATCH_EVENT);
        push_u32(&mut event_buffer, 1);
        write_record(&mut event_buffer, 88, 0, |record_payload| {
            record_payload.extend_from_slice(payload)
        });
        assert_eq!(
            decode_effect_event_batch(&event_buffer),
            Err(CodecError::UnknownOpcode {
                stream: "EffectEvent",
                opcode: 88
            })
        );
    }
}

/// The bytes that `src/app/desktop/notification.clvr` writes for this command.
const NOTIFICATION_SHOW_WIRE: &[u8] = b"TNJC\x01\0\0\0\x01\x07\0\0\0\0\0\0\0\x02\
    \x01\0\0\0T\0\0\0\0\0\0\0\0\x01\0\0\0t\x01\0\0\0\x01\0\0\0a\x01\0\0\0A";

#[test]
fn notification_cmd_matches_the_clever_codec() {
    let show = NotificationCmd::Show {
        notification_id: 7,
        specification: NotificationSpec {
            title: String::from("T"),
            tag: String::from("t"),
            urgency: NotificationUrgency::Critical,
            actions: vec![NotificationAction {
                action_id: String::from("a"),
                label: String::from("A"),
            }],
            ..NotificationSpec::default()
        },
    };
    assert_eq!(encode_notification_cmd(&show), NOTIFICATION_SHOW_WIRE);
    assert_eq!(decode_notification_cmd(NOTIFICATION_SHOW_WIRE), Ok(show));

    for cut in 0..NOTIFICATION_SHOW_WIRE.len() {
        assert!(
            decode_notification_cmd(&NOTIFICATION_SHOW_WIRE[..cut]).is_err(),
            "cut at {cut}"
        );
    }
    for (byte, bad) in [(0, b'X'), (4, 9), (8, 9), (17, 9)] {
        let mut wire = NOTIFICATION_SHOW_WIRE.to_vec();
        wire[byte] = bad;
        assert!(decode_notification_cmd(&wire).is_err(), "byte {byte}");
    }
    let mut forged_count = NOTIFICATION_SHOW_WIRE.to_vec();
    forged_count[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_notification_cmd(&forged_count),
        Err(CodecError::LengthOverflow {
            stream: "SystemNotificationCmd"
        })
    );
}

#[test]
fn notification_cmds_and_changes_roundtrip_in_batches() {
    let commands = vec![
        EffectCmd::Notification {
            task_id: 1,
            command: NotificationCmd::Show {
                notification_id: 1,
                specification: NotificationSpec::default(),
            },
        },
        EffectCmd::Notification {
            task_id: 2,
            command: NotificationCmd::Withdraw { notification_id: 1 },
        },
    ];
    assert_eq!(
        decode_effect_batch(&encode_effect_batch(&commands)),
        Ok(commands)
    );

    let events: Vec<EffectEvent> = [
        NotificationChange::Shown { interactive: false },
        NotificationChange::Shown { interactive: true },
        NotificationChange::Activated,
        NotificationChange::ActionClicked {
            action_id: String::from("reply"),
        },
        NotificationChange::Dismissed,
        NotificationChange::Withdrawn,
        NotificationChange::Expired,
        NotificationChange::Lost,
    ]
    .into_iter()
    .map(|change| EffectEvent::Notification { task_id: 1, change })
    .collect();
    let wire = encode_effect_event_batch(&events);
    assert_eq!(decode_effect_event_batch(&wire), Ok(events));

    let mut unknown_change = encode_effect_event_batch(&[EffectEvent::Notification {
        task_id: 1,
        change: NotificationChange::Expired,
    }]);
    unknown_change[30] = 7;
    assert!(decode_effect_event_batch(&unknown_change).is_err());
}

#[test]
fn validate_open_url_enforces_schemes_length_and_hygiene() {
    assert_eq!(
        validate_open_url("https://example.com/path?query=1&b=2#frag"),
        Ok("https://example.com/path?query=1&b=2#frag")
    );
    assert_eq!(
        validate_open_url("HTTP://EXAMPLE.ORG"),
        Ok("HTTP://EXAMPLE.ORG")
    );
    assert_eq!(
        validate_open_url("mailto:user@example.com"),
        Ok("mailto:user@example.com")
    );

    let prefix = "https://example.com/";
    let exact_limit_url = format!("{prefix}{}", "a".repeat(MAX_OPEN_URL_LENGTH - prefix.len()));
    assert_eq!(exact_limit_url.len(), MAX_OPEN_URL_LENGTH);
    assert_eq!(
        validate_open_url(&exact_limit_url),
        Ok(exact_limit_url.as_str())
    );

    let over_limit_url = format!(
        "{prefix}{}",
        "a".repeat(MAX_OPEN_URL_LENGTH - prefix.len() + 1)
    );
    assert!(validate_open_url(&over_limit_url).is_err());

    for rejected in [
        "",
        "http://",
        "https://",
        "HTTPS://",
        "mailto:",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,<script>",
        "ftp://example.com/file",
        "https://example.com/bad space",
        "https://example.com/\ttab",
        "https://example.com/\nnewline",
        "https://example.com/\rreturn",
        "https://example.com/\0nul",
        "https://example.com/\x7fdel",
    ] {
        assert!(
            validate_open_url(rejected).is_err(),
            "expected URL to be rejected: {rejected:?}"
        );
    }
}
