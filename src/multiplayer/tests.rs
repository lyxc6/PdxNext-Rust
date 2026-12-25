//! Unit tests for the multiplayer service layer.

use super::*;
use crate::contracts::{DlcEntry, GameInstallation, PlaySet, PlaySetMod, SupportLevel};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

fn test_game() -> GameInstallation {
    GameInstallation {
        id: "ck3".to_string(),
        raw_game_id: "ck3".to_string(),
        display_name: "Crusader Kings III".to_string(),
        version: "1.16.0".to_string(),
        raw_version: "1.16.0".to_string(),
        install_root: PathBuf::from(r"C:\Games\CK3"),
        launcher_settings_path: PathBuf::from(r"C:\Games\CK3\launcher-settings.json"),
        user_data_dir: PathBuf::from(r"C:\Users\Test\Documents\Paradox Interactive\Crusader Kings III"),
        exe_path: PathBuf::from(r"C:\Games\CK3\binaries\ck3.exe"),
        exe_args: Vec::new(),
        format_version: "1".to_string(),
        support: SupportLevel::Full,
        capabilities: crate::contracts::Capabilities::for_game("ck3", SupportLevel::Full),
        app_id: Some(1158310),
        theme_file: None,
        dlc_path: PathBuf::from(r"C:\Games\CK3\game\dlc"),
        mod_path: PathBuf::from(r"C:\Users\Test\Documents\Paradox Interactive\Crusader Kings III\mod"),
        discovery_source: "test".to_string(),
        missing: false,
    }
}

fn test_dlc(id: &str, enabled: bool) -> DlcEntry {
    DlcEntry {
        id: id.to_string(),
        name: format!("DLC {id}"),
        description: String::new(),
        path: PathBuf::new(),
        relative_path: format!("dlc/{id}.dlc"),
        thumbnail_path: None,
        steam_id: None,
        pops_id: id.to_string(),
        owned: Some(true),
        content_state: String::new(),
        enabled,
        manageable: true,
        third_party: false,
    }
}

fn test_manifest(version: &str, playset: Option<&str>, dlc_enabled: &[&str], mods: &[(&str, usize)]) -> PreflightManifest {
    PreflightManifest {
        format: MANIFEST_FORMAT.to_string(),
        generated_at: "2026-01-01T00:00:00Z".to_string(),
        game_id: "ck3".to_string(),
        game_name: "Crusader Kings III".to_string(),
        game_version: version.to_string(),
        raw_version: version.to_string(),
        format_version: "1".to_string(),
        playset_name: playset.map(str::to_string),
        dlc: vec![
            ManifestDlc {
                id: "dlc001".to_string(),
                name: "DLC 001".to_string(),
                enabled: dlc_enabled.contains(&"dlc001"),
                owned: Some(true),
            },
            ManifestDlc {
                id: "dlc002".to_string(),
                name: "DLC 002".to_string(),
                enabled: dlc_enabled.contains(&"dlc002"),
                owned: Some(true),
            },
        ],
        mods: mods
            .iter()
            .map(|(id, pos)| ManifestMod {
                mod_id: (*id).to_string(),
                name: format!("Mod {id}"),
                enabled: true,
                position: *pos,
            })
            .collect(),
    }
}

#[test]
fn preflight_build_export_parse_and_diff_roundtrip() {
    let game = test_game();
    let playset = PlaySet {
        id: "ps1".to_string(),
        game_id: "ck3".to_string(),
        name: "MP Vanilla+".to_string(),
        active: true,
        mods: vec![
            PlaySetMod { mod_id: "ugc.1".to_string(), enabled: true, position: 0 },
            PlaySetMod { mod_id: "ugc.2".to_string(), enabled: true, position: 1 },
        ],
        disabled_dlcs: Vec::new(),
        updated_at: String::new(),
    };
    let mut names = std::collections::BTreeMap::new();
    names.insert("ugc.1".to_string(), "Better UI".to_string());
    names.insert("ugc.2".to_string(), "Map Tweaks".to_string());
    let manifest = build_manifest(
        &game,
        &[test_dlc("dlc001", true), test_dlc("dlc002", false)],
        Some(&playset),
        &names,
    );
    assert_eq!(manifest.playset_name.as_deref(), Some("MP Vanilla+"));
    assert_eq!(manifest.mods[0].name, "Better UI");
    assert_eq!(manifest.mods[1].position, 1);
    let json = manifest_to_json(&manifest).expect("serialize");
    let parsed = parse_manifest(&format!("\u{feff}{json}")).expect("parse");
    assert_eq!(parsed, manifest);
    let diff = diff_manifests(&parsed, &manifest);
    assert!(diff.is_consistent());
    assert_eq!(diff.summary.matches, diff.items.len());
}

#[test]
fn preflight_diff_reports_version_dlc_playset_and_mod_order() {
    let local = test_manifest("1.16.0", Some("Host"), &["dlc001"], &[("ugc.1", 0), ("ugc.2", 1)]);
    let peer = test_manifest("1.16.1", Some("Guest"), &["dlc001", "dlc002"], &[("ugc.2", 0), ("ugc.3", 1)]);
    let diff = diff_manifests(&local, &peer);
    assert!(!diff.is_consistent());
    assert_eq!(diff.summary.mismatches, 4); // version, playset, dlc002 toggle, mod order
    assert_eq!(diff.summary.missing_local, 1); // ugc.3
    assert_eq!(diff.summary.missing_peer, 1); // ugc.1
    let categories: Vec<DiffCategory> = diff.items.iter().map(|item| item.category).collect();
    assert!(categories.contains(&DiffCategory::Version));
    assert!(categories.contains(&DiffCategory::Dlc));
    assert!(categories.contains(&DiffCategory::Playset));
    assert!(categories.contains(&DiffCategory::Mod));
    assert!(diff.items.iter().any(|item| item.category == DiffCategory::Version
        && item.status == DiffStatus::Mismatch));
    assert!(diff.items.iter().any(|item| item.category == DiffCategory::Dlc
        && item.status == DiffStatus::Mismatch));
    assert!(diff.items.iter().any(|item| item.category == DiffCategory::Mod && item.status == DiffStatus::MissingLocal));
    assert!(diff.items.iter().any(|item| item.category == DiffCategory::Mod && item.status == DiffStatus::MissingPeer));
}

#[test]
fn stun_binding_request_and_response_roundtrip() {
    let txn = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC];
    let request = encode_binding_request(&txn);
    assert_eq!(request.len(), 20);
    assert_eq!(&request[0..2], &0x0001u16.to_be_bytes());
    assert_eq!(&request[4..8], &0x2112_A442u32.to_be_bytes());
    assert_eq!(&request[8..20], &txn);

    let mapped = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)), 54120);
    let response = encode_binding_response(&txn, mapped);
    let decoded = decode_binding_response(&response, &txn).expect("decode");
    assert_eq!(decoded.mapped_address, mapped);
    assert!(decoded.xor_mapped);

    let mut bad_txn = response.clone();
    bad_txn[8] ^= 0xFF;
    assert!(decode_binding_response(&bad_txn, &txn).is_err());
    assert!(decode_binding_response(&request, &txn).is_err());
    assert!(decode_binding_response(&[0u8; 10], &txn).is_err());
}

#[test]
fn nat_classification_and_jitter() {
    let a = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)), 54120);
    let b = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)), 54120);
    assert_eq!(classify_nat_mapping(&[a, b]), NatMapping::EndpointIndependent);
    let c = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)), 54121);
    assert_eq!(classify_nat_mapping(&[a, c]), NatMapping::PortDependent);
    let cgnat = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(100, 64, 1, 2)), 54120);
    assert_eq!(classify_nat_mapping(&[a, cgnat]), NatMapping::CgnatOrPrivate);
    assert_eq!(classify_nat_mapping(&[a]), NatMapping::Insufficient);
    assert_eq!(jitter_of(&[10.0, 14.0, 12.0]), Some(3.0));
    assert_eq!(jitter_of(&[10.0]), None);
}

#[test]
fn virtual_adapter_parser_is_read_only_and_recognizes_common_vpns() {
    let text = r#"
Ethernet adapter Ethernet:

   Connection-specific DNS Suffix  . :
   IPv4 Address. . . . . . . . . . . : 192.168.1.20
   Subnet Mask . . . . . . . . . . . : 255.255.255.0

Unknown adapter Tailscale:

   Connection-specific DNS Suffix  . : tailnet.example
   IPv4 Address. . . . . . . . . . . : 100.88.12.3
   Subnet Mask . . . . . . . . . . . : 255.255.255.0

Unknown adapter WireGuard Tunnel:

   IPv4 Address. . . . . . . . . . . : 10.9.0.2
   IPv4 Address. . . . . . . . . . . : fd00::1 (preferred)

Ethernet adapter ZeroTier Virtual Network:

   IPv4 Address. . . . . . . . . . . : 10.147.20.5
"#;
    let adapters = parse_virtual_adapters(text);
    assert_eq!(adapters.len(), 3);
    assert_eq!(adapters[0].kind, "Tailscale");
    assert_eq!(adapters[0].ipv4, vec!["100.88.12.3"]);
    assert_eq!(adapters[1].kind, "WireGuard");
    assert_eq!(adapters[1].ipv4, vec!["10.9.0.2"]);
    assert_eq!(adapters[2].kind, "ZeroTier");
}

#[test]
fn backend_capability_table_matches_verified_switches() {
    let eu5 = backend_capability("eu5").expect("eu5 entry");
    assert!(eu5.backends.contains(&MultiplayerBackend::Steam));
    assert!(eu5.backends.contains(&MultiplayerBackend::Nakama));
    assert!(eu5.launch_hints.iter().any(|arg| *arg == "-steam"));
    assert!(eu5.launch_hints.iter().any(|arg| *arg == "-nakama"));
    let stellaris = backend_capability("stellaris").expect("stellaris entry");
    assert!(stellaris.launch_hints.iter().any(|arg| *arg == "-nakama"));
    let hoi4 = backend_capability("hoi4").expect("hoi4 entry");
    assert_eq!(hoi4.backends, vec![MultiplayerBackend::Steam]);
    for id in ["ck3", "victoria3"] {
        let cap = backend_capability(id).expect("game entry");
        assert_eq!(cap.backends, vec![MultiplayerBackend::Nakama]);
        assert!(cap.launch_hints.is_empty());
        assert!(cap.note_zh.contains("-direct_ip"));
    }
    assert!(backend_capability("unknown_game").is_none());
    assert!(contains_debug_mode("-nakama -debug_mode"));
    assert!(!contains_debug_mode("-debug_mode_extra"));
    assert!(!contains_debug_mode(""));
}

#[test]
fn save_header_detects_uncompressed_ck3_and_inner_pk_zip() {
    let ck3 = b"SAV0\nmeta_data={ version=\"1.16.0\" }";
    let info = snapshot::classify_save_bytes(ck3);
    assert_eq!(info.compression, SaveCompression::Uncompressed);
    assert!(!info.compressed);
    assert_eq!(info.body_offset, 5);
    assert!(header_entropy(ck3) > 2.0);

    let mut vic3 = b"SAV0\r\nPK\x03\x04\x14\x00\x00\x00".to_vec();
    vic3.extend_from_slice(&[0u8; 64]);
    let info = snapshot::classify_save_bytes(&vic3);
    assert_eq!(info.compression, SaveCompression::CompressedZip);
    assert!(info.compressed);
    assert_eq!(info.body_offset, 6);

    let mut eu5 = b"PK\x03\x04\x14\x00\x00\x00".to_vec();
    eu5.extend_from_slice(&[0u8; 64]);
    let info = snapshot::classify_save_bytes(&eu5);
    assert_eq!(info.compression, SaveCompression::ZipArchive);
    assert!(info.compressed);

    let info = snapshot::classify_save_bytes(b"\x00\x01\x02\x03");
    assert_eq!(info.compression, SaveCompression::Unknown);
}

#[test]
fn snapshot_manifest_includes_sha256_and_purpose_scope() {
    let dir = std::env::temp_dir().join(format!("pdxnext-mp-test-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("test.ck3");
    fs::write(&path, b"SAV0\nmeta_data={ version=\"1.16.0\" }").expect("write save");
    let game = test_game();
    let entry = crate::contracts::SaveEntry {
        id: "test".to_string(),
        game_id: "ck3".to_string(),
        path: path.clone(),
        file_name: "test.ck3".to_string(),
        size_bytes: 0,
        modified: String::new(),
        in_game_date: String::new(),
        version: "1.16.0".to_string(),
        player: String::new(),
        country: String::new(),
        is_backup: false,
        backup_path: None,
    };
    let manifest = build_snapshot_manifest(&game, &[entry]).expect("manifest");
    assert_eq!(manifest.items.len(), 1);
    assert_eq!(manifest.items[0].sha256.len(), 64);
    assert_eq!(manifest.items[0].header.compression, SaveCompression::Uncompressed);
    assert!(manifest.scope_note_zh.contains("不跳过游戏内进房传档"));
    let json = snapshot_manifest_to_json(&manifest).expect("json");
    let parsed: SnapshotManifest = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.items, manifest.items);
    let _ = fs::remove_file(&path);
    let _ = fs::remove_dir(&dir);
}
