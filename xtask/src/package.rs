//! Packaging task - owned by the installer workstream.
//!
//! `cargo xtask package` turns the release build into the release artifacts:
//!
//! * `dist/installer/PdxNext-Setup-<version>.exe` - Inno Setup installer
//!   (`installer/inno/PdxNext.iss`), per-user by default, LZMA2, optional
//!   signing through `PDXNEXT_SIGNTOOL` + `PDXNEXT_SIGN_COMMAND`.
//! * `dist/installer/PdxNext-Portable-<version>.zip` - portable ZIP with the
//!   same `pdxnext-rust.exe` (no `install-mode.txt`, so the app treats it as a
//!   portable run and keeps data in `%LOCALAPPDATA%\PdxNext-Rust\data`).
//! * `dist/installer/update.json` - update manifest consumed by
//!   `src/updates/mod.rs` (schemaVersion 1, plus additive Inno/portable fields).
//!
//! The version comes only from the root `Cargo.toml`; nothing else is allowed
//! to hard-code it. The release binary is built through the shared xtask build
//! lock (`crate::build::cargo`), so this task never runs cargo in parallel.

use crate::paths::Context;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const SETUP_SCRIPT: &str = "installer/inno/PdxNext.iss";
const PRODUCT: &str = "pdxnext-rust";
const RELEASE_BASE: &str = "https://github.com/lyxc6/PdxNext-Rust/releases/download";
const RELEASE_TAG: &str = "https://github.com/lyxc6/PdxNext-Rust/releases/tag";

pub fn package(context: &Context) -> Result<(), String> {
    let root = &context.root;
    let version = crate_version(root)?;
    let numeric = numeric_version(&version)?;
    let script = root.join(SETUP_SCRIPT);
    if !script.is_file() {
        return Err(format!("missing Inno Setup script: {}", script.display()));
    }
    let iscc = find_iscc().ok_or_else(|| {
        "ISCC.exe not found. Install Inno Setup 7 (or 6) or set INSTALLER_ISCC to the compiler path."
            .to_string()
    })?;

    let sdk_inputs = crate::sdk_bundle::Inputs::load()?;
    let bundle = sdk_inputs.stage(context)?;

    // Build the release binaries through the shared build lock, one target dir,
    // fixed job count and `--locked`. Packaging always needs the app and MCP exes.
    crate::build::cargo(
        context,
        &["build", "--release", "--bin", "pdxnext-rust", "--bin", "pdxnext-mcp"],
        "cargo build --release --bin pdxnext-rust --bin pdxnext-mcp",
    )?;
    let release_dir = context.target_dir().join("release");
    let payload = release_dir.join("pdxnext-rust.exe");
    let mcp_payload = release_dir.join("pdxnext-mcp.exe");
    if !payload.is_file() {
        return Err(format!(
            "release payload missing after build: {}",
            payload.display()
        ));
    }
    if !mcp_payload.is_file() {
        return Err(format!(
            "release MCP payload missing after build: {}",
            mcp_payload.display()
        ));
    }
    let payload_bytes = std::fs::read(&payload)
        .map_err(|error| format!("read {}: {error}", payload.display()))?;
    if payload_bytes.len() < 2 || &payload_bytes[..2] != b"MZ" {
        return Err(format!(
            "release payload is not a PE image: {}",
            payload.display()
        ));
    }
    let mcp_bytes = std::fs::read(&mcp_payload)
        .map_err(|error| format!("read {}: {error}", mcp_payload.display()))?;
    if mcp_bytes.len() < 2 || &mcp_bytes[..2] != b"MZ" {
        return Err(format!(
            "release MCP payload is not a PE image: {}",
            mcp_payload.display()
        ));
    }

    let dist = if sdk_inputs.development {
        bundle.join("artifacts")
    } else {
        root.join("dist").join("installer")
    };
    let release_files = crate::sdk_bundle::release_files(&bundle, &payload_bytes, &mcp_bytes)?;
    let payload = bundle.join("pdxnext-rust.exe");
    let mcp_payload = bundle.join("pdxnext-mcp.exe");
    crate::paths::atomic_write(&payload, &payload_bytes)?;
    crate::paths::atomic_write(&mcp_payload, &mcp_bytes)?;
    std::fs::create_dir_all(&dist)
        .map_err(|error| format!("create {}: {error}", dist.display()))?;
    let setup_name = format!("PdxNext-Setup-{version}.exe");
    let setup_path = dist.join(&setup_name);
    let _ = std::fs::remove_file(&setup_path);

    run_iscc(context, &iscc, &script, &payload, &mcp_payload, &bundle, &dist, &numeric)?;
    if !setup_path.is_file() {
        return Err(format!(
            "ISCC finished but did not produce {}",
            setup_path.display()
        ));
    }

    let portable_name = format!("PdxNext-Portable-{version}.zip");
    let portable_path = dist.join(&portable_name);
    let portable_bytes =
        write_portable_zip(&portable_path, &version, &payload_bytes, &mcp_bytes, release_files)?;

    let setup_bytes = std::fs::read(&setup_path)
        .map_err(|error| format!("read {}: {error}", setup_path.display()))?;
    let setup_sha = sha256_hex(&setup_bytes);
    let portable_sha = sha256_hex(&portable_bytes);
    let published = utc_timestamp(SystemTime::now());
    let manifest = release_manifest(
        &version,
        &setup_name,
        setup_bytes.len() as u64,
        &setup_sha,
        &portable_name,
        portable_bytes.len() as u64,
        &portable_sha,
        &published,
    );
    let manifest_path = dist.join("update.json");
    let manifest_text = format!(
        "{}\n",
        serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?
    );
    if !sdk_inputs.development {
        crate::paths::atomic_write(&manifest_path, manifest_text.as_bytes())?;
    }

    println!("xtask: package");
    println!("  version   {version}");
    println!("  setup     {} ({setup_sha})", setup_path.display());
    println!("  portable  {} ({portable_sha})", portable_path.display());
    if sdk_inputs.development {
        println!("  local SDK verification package (development)");
    } else {
        println!("  manifest  {}", manifest_path.display());
    }
    Ok(())
}

/// Run ISCC to compile the Inno Setup installer.
fn run_iscc(
    context: &Context,
    iscc: &Path,
    script: &Path,
    payload: &Path,
    mcp_payload: &Path,
    bundle: &Path,
    output_dir: &Path,
    numeric: &str,
) -> Result<(), String> {
    let mut command = Command::new(iscc);
    command
        .current_dir(&context.root)
        .arg(format!("/DAppVersion={numeric}"))
        .arg(format!("/DRepoRoot={}", context.root.display()))
        .arg(format!("/DPayload={}", payload.display()))
        .arg(format!("/DMcpPayload={}", mcp_payload.display()))
        .arg(format!("/DSdkBundle={}", bundle.display()))
        .arg(format!("/DOutputDir={}", output_dir.display()))
        .arg("/Qp")
        .arg(script);
    // Optional signing: only when the caller supplies both a tool name and a
    // command; the script emits SignTool/SignedUninstaller only when defined.
    let sign_name = std::env::var("PDXNEXT_SIGNTOOL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .filter(|value| {
            value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        });
    let sign_command = std::env::var("PDXNEXT_SIGN_COMMAND")
        .ok()
        .filter(|value| !value.trim().is_empty());
    if let (Some(name), Some(sign_command)) = (sign_name, sign_command) {
        command
            .arg(format!("/DSignToolName={name}"))
            .arg(format!("/S{name}={sign_command}"));
    }
    let status = command
        .status()
        .map_err(|error| format!("run ISCC ({}): {error}", iscc.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("ISCC failed: {status}"))
    }
}

/// Read `version` from the `[package]` section of the root `Cargo.toml`.
fn crate_version(root: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|error| format!("read Cargo.toml: {error}"))?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package {
            if let Some(rest) = line.strip_prefix("version") {
                let rest = rest.trim_start();
                if let Some(value) = rest.strip_prefix('=') {
                    let value = value.trim().trim_matches('"');
                    if !value.is_empty() {
                        return Ok(value.to_string());
                    }
                }
            }
        }
    }
    Err("Cargo.toml [package] version not found".to_string())
}

/// Inno's `VersionInfoVersion` accepts up to four numeric components; map a
/// semver string (`1.2.3`, `1.2.3-beta.1`) to `1.2.3` (pre-release suffixes
/// are ignored, matching `compare_versions` in src/updates).
fn numeric_version(version: &str) -> Result<String, String> {
    let core = version.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    if parts.is_empty()
        || parts.len() > 4
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(format!("invalid version in Cargo.toml: {version}"));
    }
    let mut numeric = parts.join(".");
    while numeric.split('.').count() < 3 {
        numeric.push_str(".0");
    }
    Ok(numeric)
}

/// Locate the Inno Setup command-line compiler.
fn find_iscc() -> Option<PathBuf> {
    if let Some(explicit) =
        std::env::var_os("INSTALLER_ISCC").or_else(|| std::env::var_os("PDXNEXT_ISCC"))
    {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("ISCC.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        for edition in ["Inno Setup 7", "Inno Setup 6"] {
            roots.push(PathBuf::from(&local).join("Programs").join(edition));
        }
    }
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(program_files) = std::env::var_os(key) {
            for edition in ["Inno Setup 7", "Inno Setup 6", "Inno Setup 5"] {
                roots.push(PathBuf::from(&program_files).join(edition));
            }
        }
    }
    roots
        .into_iter()
        .map(|dir| dir.join("ISCC.exe"))
        .find(|candidate| candidate.is_file())
}

/// Portable ZIP: `pdxnext-rust.exe`, `pdxnext-mcp.exe` plus `README.txt`,
/// stored without `install-mode.txt` so `src/updates/installation.rs` detects
/// Portable mode.
fn write_portable_zip(
    path: &Path,
    version: &str,
    payload: &[u8],
    mcp_payload: &[u8],
    mut release_files: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, String> {
    let readme = format!(
        "PdxNext-Rust {version} (portable)\n\
         Run pdxnext-rust.exe directly; no installer is needed.\n\
         Data: %LOCALAPPDATA%\\PdxNext-Rust\\data unless PDXNEXT_DATA_ROOT or --data-root is set.\n\
         This ZIP has no install-mode.txt, so the app runs in portable mode.\n"
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("pdxnext-rust.exe".to_string(), payload.to_vec()),
        ("pdxnext-mcp.exe".to_string(), mcp_payload.to_vec()),
        ("README.txt".to_string(), readme.into_bytes()),
    ];
    entries.append(&mut release_files);
    let bytes = build_zip(&entries);
    crate::paths::atomic_write(path, &bytes)?;
    Ok(bytes)
}

/// Minimal deterministic ZIP writer (stored entries, UTF-8 names, fixed DOS
/// timestamp). The installer itself uses LZMA2; the portable ZIP keeps stored
/// entries so packaging needs no additional crate or external tool.
fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    const DOS_TIME: u16 = 0;
    const DOS_DATE: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let offset = out.len() as u32;
        let size = data.len() as u32;
        // Local file header.
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0x0800);
        push_u16(&mut out, 0); // stored
        push_u16(&mut out, DOS_TIME);
        push_u16(&mut out, DOS_DATE);
        push_u32(&mut out, crc);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name_bytes.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        // Central directory header.
        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20); // made by
        push_u16(&mut central, 20); // needed
        push_u16(&mut central, 0x0800);
        push_u16(&mut central, 0);
        push_u16(&mut central, DOS_TIME);
        push_u16(&mut central, DOS_DATE);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(&mut central, name_bytes.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);
    out
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// SHA-256 (FIPS 180-4), implemented here so the standalone xtask crate needs
/// no extra dependency and its lockfile stays untouched.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[index * 4],
                chunk[index * 4 + 1],
                chunk[index * 4 + 2],
                chunk[index * 4 + 3],
            ]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

/// The release manifest. Schema fields read by `src/updates/mod.rs`
/// (`product`, `version`, `notes`, `url`, `sha256`, `channel`) keep their
/// names; installer/portable details are additive so older readers ignore them.
#[allow(clippy::too_many_arguments)]
fn release_manifest(
    version: &str,
    setup_name: &str,
    setup_size: u64,
    setup_sha: &str,
    portable_name: &str,
    portable_size: u64,
    portable_sha: &str,
    published: &str,
) -> serde_json::Value {
    let download = format!("{RELEASE_BASE}/v{version}/");
    json!({
        "schemaVersion": 1,
        "product": PRODUCT,
        "version": version,
        "channel": "stable",
        "notes": format!("PdxNext-Rust {version}"),
        "releaseNotes": format!("PdxNext-Rust {version}"),
        "url": format!("{download}{setup_name}"),
        "setupUrl": format!("{download}{setup_name}"),
        "sha256": setup_sha,
        "size": setup_size,
        "releaseNotesUrl": format!("{RELEASE_TAG}/v{version}"),
        "publishedUtc": published,
        "installer": "inno",
        "installerKind": "inno",
        "setupArgs": {
            "silent": ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER"],
            "scope": "perUser",
            "elevation": "never"
        },
        "portable": {
            "fileName": portable_name,
            "url": format!("{download}{portable_name}"),
            "sha256": portable_sha,
            "size": portable_size
        }
    })
}

/// `yyyy-MM-ddTHH:mm:ssZ` from a system time.
fn utc_timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn crc32_matches_standard_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn numeric_version_drops_prerelease_and_pads() {
        assert_eq!(numeric_version("1.2.3").unwrap(), "1.2.3");
        assert_eq!(numeric_version("1.2.3-beta.1").unwrap(), "1.2.3");
        assert_eq!(numeric_version("1.2").unwrap(), "1.2.0");
        assert_eq!(numeric_version("v2.0.0.1").unwrap(), "2.0.0.1");
        assert!(numeric_version("abc").is_err());
    }

    #[test]
    fn zip_has_expected_structure_and_crc() {
        let payload = b"MZ-test-payload".to_vec();
        let bytes = build_zip(&[("pdxnext-rust.exe".to_string(), payload.clone())]);
        assert_eq!(&bytes[..4], &[0x50, 0x4b, 0x03, 0x04]);
        let name = b"pdxnext-rust.exe";
        let header_end = 30 + name.len();
        assert_eq!(&bytes[30..header_end], name);
        assert_eq!(&bytes[header_end..header_end + payload.len()], &payload[..]);
        // End of central directory record at the tail (22 bytes, no comment).
        let eocd = &bytes[bytes.len() - 22..];
        assert_eq!(&eocd[..4], &[0x50, 0x4b, 0x05, 0x06]);
        let entries = u16::from_le_bytes([eocd[10], eocd[11]]);
        assert_eq!(entries, 1);
    }

    #[test]
    fn manifest_keeps_legacy_fields_and_adds_inno_details() {
        let manifest = release_manifest(
            "1.2.3",
            "PdxNext-Setup-1.2.3.exe",
            10,
            "aa",
            "PdxNext-Portable-1.2.3.zip",
            5,
            "bb",
            "2026-01-01T00:00:00Z",
        );
        assert_eq!(manifest["product"], "pdxnext-rust");
        assert_eq!(manifest["version"], "1.2.3");
        assert_eq!(manifest["channel"], "stable");
        assert_eq!(manifest["sha256"], "aa");
        assert_eq!(manifest["size"], 10);
        assert_eq!(
            manifest["url"],
            "https://github.com/lyxc6/PdxNext-Rust/releases/download/v1.2.3/PdxNext-Setup-1.2.3.exe"
        );
        assert_eq!(manifest["installer"], "inno");
        assert_eq!(manifest["setupArgs"]["elevation"], "never");
        assert_eq!(manifest["setupArgs"]["scope"], "perUser");
        assert_eq!(manifest["portable"]["sha256"], "bb");
    }

    #[test]
    fn civil_timestamp_is_utc() {
        assert_eq!(utc_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)),
            "2001-09-09T01:46:40Z"
        );
    }
}
