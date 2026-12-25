//! Pure presentation helpers for the multiplayer page, unit-tested without GPU.

use crate::contracts::SupportLevel;
use crate::multiplayer::{
    backend_capability, contains_debug_mode, header_entropy, parse_manifest,
    classify_save_bytes, SaveCompression, StatusKind,
};
use crate::ui::pages::multiplayer::actions::snapshot_purpose;
use crate::ui::shared::Lang;

#[test]
fn backend_info_and_debug_flag_surface_in_page_model() {
    let cap = backend_capability("eu5").expect("eu5 capability");
    assert!(cap.backends.len() >= 2);
    assert!(contains_debug_mode("-debug_mode -nakama"));
    assert_eq!(snapshot_purpose(Lang::Zh), "换房主续档、OOS 回档、局后共享");
    assert!(snapshot_purpose(Lang::En).contains("Host migration"));
    assert_eq!(StatusKind::Ok.label_zh(), "一致");
    let _ = SupportLevel::Full;
}

#[test]
fn peer_manifest_parse_guards_invalid_input() {
    assert!(parse_manifest("not json").is_err());
    let valid = r#"{
        "format": "pdxnext.multiplayer.preflight.v1",
        "generated_at": "2026-01-01T00:00:00Z",
        "game_id": "ck3",
        "game_name": "Crusader Kings III",
        "game_version": "1.16.0",
        "raw_version": "1.16.0",
        "format_version": "1",
        "playset_name": "Host",
        "dlc": [],
        "mods": []
    }"#;
    let manifest = parse_manifest(valid).expect("parse peer json");
    assert_eq!(manifest.playset_name.as_deref(), Some("Host"));
    assert!(manifest.dlc.is_empty());
}

#[test]
fn snapshot_header_helper_guards_both_compression_states() {
    let raw = classify_save_bytes(b"SAV0\nmeta_data={ version=\"1.16.0\" }");
    assert_eq!(raw.compression, SaveCompression::Uncompressed);
    assert!(!raw.compression.is_compressed());
    assert!(header_entropy(b"SAV0\nmeta_data={ version=\"1.16.0\" }") > 1.0);
    let zip = classify_save_bytes(b"SAV0\r\nPK\x03\x04\x14\x00\x00\x00");
    assert!(zip.compression.is_compressed());
}
