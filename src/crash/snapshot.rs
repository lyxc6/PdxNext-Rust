//! Deterministic, local run snapshots used as crash-analysis baselines.
//!
//! Only observed process and crash-artifact facts make a run a successful
//! baseline. A snapshot records playset order, enabled flags, metadata and a
//! content digest; it never copies, changes or uploads logs, mods or saves.

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, ModEntry, ModSource, PlaySet};
use crate::games::{fs_util, loadfile};
use crate::mods;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

/// Facts observed around one launch. Missing observations remain `None`
/// instead of being inferred from the launcher exiting or staying open.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEvidence {
    /// Caller-owned launch identity; one launched process has one identity.
    pub launch_id: String,
    /// Process id returned by the launch layer.
    pub pid: Option<u32>,
    /// UTC timestamp when the process was spawned.
    pub started_at: String,
    /// UTC timestamp when process exit was observed.
    pub ended_at: Option<String>,
    /// Exit status reported by the OS for that pid.
    pub exit_code: Option<i32>,
    /// Whether the OS actually reported process exit.
    pub exit_observed: bool,
    /// Whether a crash bundle belonging to this run was observed.
    pub crash_bundle_observed: bool,
    /// Metadata that links a crash directory to the launch, when available.
    pub crash_bundle: Option<String>,
    /// Local producer of the observations, e.g. `launch_monitor`.
    pub source: String,
}

impl RunEvidence {
    /// Default observations recorded by a launcher hook before a process ends.
    pub fn pending(launch_id: impl Into<String>, pid: u32, started_at: impl Into<String>) -> Self {
        Self {
            launch_id: launch_id.into(),
            pid: Some(pid),
            started_at: started_at.into(),
            source: "launch_monitor".to_string(),
            ..Self::default()
        }
    }

    /// Record an observed clean exit. The caller must supply actual OS facts;
    /// this constructor does not inspect or invent an exit status.
    pub fn observed_exit(
        &mut self,
        ended_at: impl Into<String>,
        exit_code: i32,
        crash_bundle_observed: bool,
    ) {
        self.exit_observed = true;
        self.ended_at = Some(ended_at.into());
        self.exit_code = Some(exit_code);
        self.crash_bundle_observed = crash_bundle_observed;
    }

    /// Whether this evidence is sufficient to serve as a successful baseline.
    ///
    /// A missing exit status, a non-zero status, an observed crash bundle, a
    /// missing pid or an unobserved end is never treated as success.
    pub fn is_evidenced_success(&self) -> bool {
        let has_source = !self.source.trim().is_empty()
            && !self.source.trim().eq_ignore_ascii_case("unknown");
        let has_times = !self.started_at.trim().is_empty()
            && self
                .ended_at
                .as_deref()
                .is_some_and(|ended| !ended.trim().is_empty() && ended >= self.started_at.as_str());
        !self.launch_id.trim().is_empty()
            && self.pid.is_some_and(|pid| pid > 0)
            && has_source
            && has_times
            && self.exit_observed
            && self.exit_code == Some(0)
            && !self.crash_bundle_observed
    }

    /// Whether the observations directly establish a failed run.
    pub fn is_evidenced_failure(&self) -> bool {
        let ended = self
            .ended_at
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty());
        ended
            && (self.crash_bundle_observed
                || (self.exit_observed && self.exit_code.is_some_and(|code| code != 0)))
    }
}

/// Metadata and content identity of one playset member at snapshot time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotMod {
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub supported_version: String,
    pub enabled: bool,
    /// Position in the playset's load order, sorted before capture.
    pub position: usize,
    pub source: String,
    pub workshop_id: Option<String>,
    pub metadata_found: bool,
    /// SHA-256 over the declared mod content. `None` means unverified, never
    /// "unchanged".
    pub fingerprint: Option<String>,
    /// Raw dependency tokens read from the descriptor/metadata, as declared.
    pub dependencies: Vec<String>,
}

/// One immutable observation of a game run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSnapshot {
    pub id: String,
    pub game_id: String,
    pub captured_at: String,
    pub game_version: String,
    pub raw_game_version: String,
    pub playset_id: String,
    pub playset_name: String,
    pub playset_active: bool,
    pub load_file_revision: Option<String>,
    pub mods: Vec<SnapshotMod>,
    /// Non-fatal capture gaps, e.g. a mod directory that was absent.
    pub warnings: Vec<String>,
    pub evidence: RunEvidence,
}

/// Deterministic identifier for a launch observation.
pub fn run_snapshot_id(game_id: &str, launch_id: &str) -> String {
    let identity = format!("{game_id}\0{launch_id}");
    format!("run-{:016x}", fs_util::fnv1a64(identity.as_bytes()))
}

/// Content digest for a mod directory/archive.
///
/// Relative names, entry kinds and bytes are hashed in sorted order. Absolute
/// install paths are deliberately excluded so relocating an unchanged mod is
/// not reported as a content update. Symlinks are recorded by target text and
/// are never followed. A declared but missing path is recorded as missing.
pub fn fingerprint_mod_entry(entry: &ModEntry) -> Result<String, String> {
    let mut hasher = Sha256::new();
    hasher.update(b"pdxnext-mod-v1\0");
    let mut declared = 0usize;
    let mut present = 0usize;
    for (label, path) in [
        ("directory", entry.path.as_deref()),
        ("archive", entry.archive_path.as_deref()),
    ] {
        let Some(path) = path else {
            continue;
        };
        declared += 1;
        hasher.update(label.as_bytes());
        hasher.update([0]);
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                present += 1;
                if metadata.is_file() {
                    hasher.update(b"F\0");
                    hasher.update(metadata.len().to_be_bytes());
                    hash_file(path, &mut hasher)?;
                } else if metadata.is_dir() {
                    hasher.update(b"D\0");
                    hash_directory(path, &mut hasher)?;
                } else if metadata.file_type().is_symlink() {
                    let target = fs::read_link(path)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    hasher.update(b"L\0");
                    hasher.update(target.to_string_lossy().as_bytes());
                } else {
                    hasher.update(b"O\0");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                hasher.update(b"M\0");
            }
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
        hasher.update([0xff]);
    }
    if declared == 0 {
        return Err("未声明 path 或 archive，无法计算内容指纹".to_string());
    }
    if present == 0 {
        return Err("Mod 内容路径不存在，无法计算内容指纹".to_string());
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn hash_directory(root: &Path, hasher: &mut Sha256) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let mut entries: Vec<_> = fs::read_dir(&directory)
            .map_err(|error| format!("{}: {error}", directory.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        // Depth-first traversal must preserve the sorted order. Collect the
        // child directories and push them in reverse so the smallest is read
        // first on the next pass.
        let mut child_directories = Vec::new();
        for entry in entries {
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = fs::symlink_metadata(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            hasher.update(relative.as_bytes());
            hasher.update([0]);
            if metadata.file_type().is_symlink() {
                let target = fs::read_link(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                hasher.update(b"L\0");
                hasher.update(target.to_string_lossy().as_bytes());
            } else if metadata.is_dir() {
                hasher.update(b"D\0");
                child_directories.push(path);
            } else if metadata.is_file() {
                hasher.update(b"F\0");
                hasher.update(metadata.len().to_be_bytes());
                hash_file(&path, hasher)?;
            } else {
                hasher.update(b"O\0");
            }
            hasher.update([0xff]);
        }
        for child in child_directories.into_iter().rev() {
            stack.push(child);
        }
    }
    Ok(())
}

fn hash_file(path: &Path, hasher: &mut Sha256) -> Result<(), String> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    hasher.update([0xfe]);
    Ok(())
}

fn source_key(source: ModSource) -> &'static str {
    match source {
        ModSource::Local => "local",
        ModSource::Workshop => "workshop",
        ModSource::Registered => "registered",
        ModSource::BuiltIn => "built_in",
    }
}

/// Capture the active composition and process evidence without touching files.
///
/// `library` is normally the result of `mods::scan_mods`. Entries missing from
/// the library remain in the snapshot (so their removal is visible) but carry
/// `metadata_found = false` and no content fingerprint.
pub fn capture_run_snapshot(
    game: &GameInstallation,
    playset: &PlaySet,
    library: &[ModEntry],
    evidence: RunEvidence,
) -> AppResult<RunSnapshot> {
    capture_run_snapshot_at(game, playset, library, evidence, fs_util::now_iso())
}

/// Same as [`capture_run_snapshot`] with an injected capture timestamp.
pub fn capture_run_snapshot_at(
    game: &GameInstallation,
    playset: &PlaySet,
    library: &[ModEntry],
    evidence: RunEvidence,
    captured_at: String,
) -> AppResult<RunSnapshot> {
    if evidence.launch_id.trim().is_empty() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "运行快照缺少 launch_id，不能关联到一次实际启动",
        ));
    }
    if !playset.game_id.eq_ignore_ascii_case(&game.id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "播放集 {} 属于 {}，与当前游戏 {} 不一致",
                playset.id, playset.game_id, game.id
            ),
        ));
    }
    let mut ordered = playset.mods.clone();
    ordered.sort_by(|left, right| {
        left.position
            .cmp(&right.position)
            .then_with(|| left.mod_id.cmp(&right.mod_id))
    });
    let mut warnings = Vec::new();
    let mut mods = Vec::with_capacity(ordered.len());
    for (position, item) in ordered.into_iter().enumerate() {
        let found = library
            .iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(&item.mod_id));
        let Some(entry) = found else {
            warnings.push(format!(
                "播放集成员 {} 不在当前 Mod 库，版本和内容无法核验",
                item.mod_id
            ));
            mods.push(SnapshotMod {
                mod_id: item.mod_id.clone(),
                name: item.mod_id,
                version: String::new(),
                supported_version: String::new(),
                enabled: item.enabled,
                position,
                source: "missing".to_string(),
                workshop_id: None,
                metadata_found: false,
                fingerprint: None,
                dependencies: Vec::new(),
            });
            continue;
        };
        let fingerprint = match fingerprint_mod_entry(entry) {
            Ok(value) => Some(value),
            Err(reason) => {
                warnings.push(format!("{} 内容未能核验：{reason}", entry.id));
                None
            }
        };
        mods.push(SnapshotMod {
            mod_id: entry.id.clone(),
            name: if entry.name.trim().is_empty() {
                entry.id.clone()
            } else {
                entry.name.clone()
            },
            version: entry.version.clone(),
            supported_version: entry.supported_version.clone(),
            enabled: item.enabled,
            position,
            source: source_key(entry.source).to_string(),
            workshop_id: entry.workshop_id.clone(),
            metadata_found: true,
            fingerprint,
            dependencies: mods::dependencies_for(game, entry),
        });
    }
    let load_path = loadfile::state_path_for(game);
    let load_file_revision = match loadfile::file_revision(&load_path) {
        Ok(revision) => Some(revision),
        Err(error) => {
            warnings.push(format!("加载文件指纹不可用：{error}"));
            None
        }
    };
    Ok(RunSnapshot {
        id: run_snapshot_id(&game.id, &evidence.launch_id),
        game_id: game.id.clone(),
        captured_at,
        game_version: game.version.clone(),
        raw_game_version: game.raw_version.clone(),
        playset_id: playset.id.clone(),
        playset_name: playset.name.clone(),
        playset_active: playset.active,
        load_file_revision,
        mods,
        warnings,
        evidence,
    })
}

/// Why no evidenced successful baseline can be selected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BaselineMissing {
    NoRunsForGame,
    NoEvidencedSuccess { observed_runs: usize },
    EmptyGameId,
}

impl BaselineMissing {
    pub fn message_zh(&self) -> String {
        match self {
            Self::NoRunsForGame => "缺少运行基准：尚无该游戏的运行快照".to_string(),
            Self::NoEvidencedSuccess { observed_runs } => format!(
                "缺少运行基准：已有 {observed_runs} 条运行记录，但没有一条具备成功退出的证据（退出码 0、退出已观测且无崩溃包）"
            ),
            Self::EmptyGameId => "缺少运行基准：游戏标识为空".to_string(),
        }
    }
}

/// Result of selecting the newest evidenced successful run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BaselineChoice {
    Available { baseline: RunSnapshot },
    Missing { missing: BaselineMissing },
}

impl BaselineChoice {
    pub fn baseline(&self) -> Option<&RunSnapshot> {
        match self {
            Self::Available { baseline } => Some(baseline),
            Self::Missing { .. } => None,
        }
    }

    pub fn missing_reason(&self) -> Option<&BaselineMissing> {
        match self {
            Self::Available { .. } => None,
            Self::Missing { missing } => Some(missing),
        }
    }

    pub fn message_zh(&self) -> String {
        match self {
            Self::Available { baseline } => format!(
                "以最近有证据的成功运行为基准：{}",
                baseline.evidence.ended_at.as_deref().unwrap_or(&baseline.captured_at)
            ),
            Self::Missing { missing } => missing.message_zh(),
        }
    }
}

/// Select the latest successful run for `game_id`.
///
/// Recency is ordered by the observed end time, then capture time and id. A
/// newer failed or unobserved run does not replace a proven baseline.
pub fn recent_successful_run(game_id: &str, runs: &[RunSnapshot]) -> BaselineChoice {
    if game_id.trim().is_empty() {
        return BaselineChoice::Missing {
            missing: BaselineMissing::EmptyGameId,
        };
    }
    let observed: Vec<&RunSnapshot> = runs
        .iter()
        .filter(|run| run.game_id.eq_ignore_ascii_case(game_id))
        .collect();
    if observed.is_empty() {
        return BaselineChoice::Missing {
            missing: BaselineMissing::NoRunsForGame,
        };
    }
    let baseline = observed
        .iter()
        .copied()
        .filter(|run| run.evidence.is_evidenced_success())
        .max_by(|left, right| {
            let left_key = (
                left.evidence.ended_at.as_deref().unwrap_or(""),
                left.captured_at.as_str(),
                left.id.as_str(),
            );
            let right_key = (
                right.evidence.ended_at.as_deref().unwrap_or(""),
                right.captured_at.as_str(),
                right.id.as_str(),
            );
            left_key.cmp(&right_key)
        });
    match baseline {
        Some(found) => BaselineChoice::Available {
            baseline: found.clone(),
        },
        None => BaselineChoice::Missing {
            missing: BaselineMissing::NoEvidencedSuccess {
                observed_runs: observed.len(),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::PlaySetMod;
    use crate::games;

    fn success(id: &str, ended_at: &str) -> RunSnapshot {
        RunSnapshot {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            captured_at: "2026-01-01T00:00:00Z".to_string(),
            game_version: "1.0".to_string(),
            raw_game_version: "1.0".to_string(),
            playset_id: "ps".to_string(),
            playset_name: "Main".to_string(),
            playset_active: true,
            load_file_revision: None,
            mods: Vec::new(),
            warnings: Vec::new(),
            evidence: RunEvidence {
                launch_id: id.to_string(),
                pid: Some(10),
                started_at: "2026-01-01T00:00:00Z".to_string(),
                ended_at: Some(ended_at.to_string()),
                exit_code: Some(0),
                exit_observed: true,
                crash_bundle_observed: false,
                crash_bundle: None,
                source: "test_os_observer".to_string(),
            },
        }
    }

    #[test]
    fn evidence_requires_observed_zero_exit_and_no_crash_bundle() {
        let mut evidence = RunEvidence::pending("launch", 42, "2026-01-01T00:00:00Z");
        assert!(!evidence.is_evidenced_success());
        evidence.observed_exit("2026-01-01T00:01:00Z", 0, false);
        assert!(evidence.is_evidenced_success());
        evidence.crash_bundle_observed = true;
        assert!(!evidence.is_evidenced_success());
        assert!(evidence.is_evidenced_failure());
        evidence.crash_bundle_observed = false;
        evidence.exit_code = Some(3);
        assert!(!evidence.is_evidenced_success());
    }

    #[test]
    fn latest_success_ignores_newer_unproven_runs() {
        let mut newest = success("new", "2026-02-01T00:00:00Z");
        newest.evidence.exit_observed = false;
        newest.evidence.exit_code = None;
        let runs = vec![
            success("old", "2026-01-02T00:00:00Z"),
            success("newer", "2026-01-03T00:00:00Z"),
            newest,
        ];
        let choice = recent_successful_run("ck3", &runs);
        assert_eq!(choice.baseline().unwrap().id, "newer");
        let other = recent_successful_run("eu5", &runs);
        assert!(matches!(
            other.missing_reason(),
            Some(BaselineMissing::NoRunsForGame)
        ));
    }

    #[test]
    fn missing_baseline_is_explicit_when_only_failed_runs_exist() {
        let mut failed = success("failed", "2026-01-03T00:00:00Z");
        failed.evidence.exit_code = Some(1);
        let choice = recent_successful_run("ck3", &[failed]);
        assert_eq!(
            choice.missing_reason(),
            Some(&BaselineMissing::NoEvidencedSuccess { observed_runs: 1 })
        );
        assert!(choice.message_zh().contains("缺少运行基准"));
    }

    fn fixture_game(root: &Path) -> GameInstallation {
        let support = games::known_support("hoi4");
        GameInstallation {
            id: "hoi4".to_string(),
            raw_game_id: "hoi4".to_string(),
            display_name: "Hearts of Iron IV".to_string(),
            version: "1.17.0".to_string(),
            raw_version: "1.17.0-abc".to_string(),
            install_root: root.join("install"),
            launcher_settings_path: root.join("install/launcher-settings.json"),
            user_data_dir: root.join("user"),
            exe_path: root.join("install/game.exe"),
            exe_args: Vec::new(),
            format_version: "0".to_string(),
            support,
            capabilities: crate::contracts::Capabilities::for_game("hoi4", support),
            app_id: Some(394360),
            theme_file: None,
            dlc_path: root.join("install"),
            mod_path: root.join("user/mod"),
            discovery_source: "fixture".to_string(),
            missing: false,
        }
    }

    #[test]
    fn capture_hashes_content_and_keeps_unverified_members_visible() {
        let unique = format!("pdxnext-snapshot-{}", std::process::id());
        let root = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("mods/alpha")).unwrap();
        fs::write(root.join("mods/alpha/descriptor.mod"), b"name=\"Alpha\"\nversion=\"1\"\n").unwrap();
        let game = fixture_game(&root);
        let playset = PlaySet {
            id: "ps-1".to_string(),
            game_id: "hoi4".to_string(),
            name: "Main".to_string(),
            active: true,
            mods: vec![PlaySetMod {
                mod_id: "mod/alpha.mod".to_string(),
                enabled: true,
                position: 0,
            }],
            disabled_dlcs: Vec::new(),
            updated_at: String::new(),
        };
        let entry = ModEntry {
            id: "mod/alpha.mod".to_string(),
            game_id: "hoi4".to_string(),
            name: "Alpha".to_string(),
            version: "1".to_string(),
            supported_version: "*".to_string(),
            path: Some(root.join("mods/alpha")),
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: Some("123".to_string()),
            source: ModSource::Local,
            description: String::new(),
            tags: Vec::new(),
            enabled: false,
            in_playset: false,
            unregistered: false,
            warning: None,
        };
        let evidence = RunEvidence::pending("run-1", 7, "2026-03-01T00:00:00Z");
        let first = capture_run_snapshot_at(
            &game,
            &playset,
            &[entry.clone()],
            evidence.clone(),
            "2026-03-01T00:00:01Z".to_string(),
        )
        .unwrap();
        assert!(first.mods[0].fingerprint.as_deref().unwrap().starts_with("sha256:"));
        assert_eq!(first.mods[0].workshop_id.as_deref(), Some("123"));

        fs::write(root.join("mods/alpha/descriptor.mod"), b"name=\"Alpha\"\nversion=\"1\"\nchanged").unwrap();
        let second = capture_run_snapshot_at(
            &game,
            &playset,
            &[entry],
            evidence,
            "2026-03-01T00:00:02Z".to_string(),
        )
        .unwrap();
        assert_ne!(first.mods[0].fingerprint, second.mods[0].fingerprint);

        let missing = capture_run_snapshot_at(
            &game,
            &playset,
            &[],
            RunEvidence::pending("run-2", 8, "2026-03-01T00:00:00Z"),
            "2026-03-01T00:00:03Z".to_string(),
        )
        .unwrap();
        assert!(!missing.mods[0].metadata_found);
        assert!(missing.warnings.iter().any(|warning| warning.contains("不在当前 Mod 库")));
        let _ = fs::remove_dir_all(&root);
    }
}
