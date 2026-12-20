//! Shared data contracts for the local crash-analysis domain.
//!
//! All fields added after the first cached-analysis schema are `serde(default)`
//! so older cache documents remain readable. The raw paths stay in memory for
//! local navigation; redaction happens only when rendering/exporting a report.

use crate::contracts::ModSource;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    CrashBundle,
    #[default]
    CurrentLogs,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogRole {
    CrashException,
    CrashMeta,
    CrashLog,
    Minidump,
    CurrentLog,
    PreviousLog,
    InstallLog,
    CrashReporter,
    #[default]
    Log,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessScope {
    CrashSnapshot,
    CurrentProcess,
    PreviousProcess,
    Auxiliary,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStrength {
    Direct,
    Corroborated,
    Indirect,
    Hint,
    #[default]
    Unknown,
}

impl EvidenceStrength {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Direct => "直接证据",
            Self::Corroborated => "多源印证",
            Self::Indirect => "间接变化",
            Self::Hint => "提示",
            Self::Unknown => "未知",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Direct => 4,
            Self::Corroborated => 3,
            Self::Indirect => 2,
            Self::Hint => 1,
            Self::Unknown => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    Critical,
    Warning,
    #[default]
    Info,
}

impl FindingSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Critical => "严重",
            Self::Warning => "警告",
            Self::Info => "提示",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Critical => 3,
            Self::Warning => 2,
            Self::Info => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisVerdict {
    CrashDetected,
    CrashArtifactWithoutDirectEvidence,
    AnomaliesWithoutCrash,
    HintsOnly,
    #[default]
    NoEvidence,
}

impl AnalysisVerdict {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::CrashDetected => "检测到真实崩溃",
            Self::CrashArtifactWithoutDirectEvidence => "存在崩溃产物，但直接文本证据不足",
            Self::AnomaliesWithoutCrash => "发现日志异常，但不足以判定为真实崩溃",
            Self::HintsOnly => "仅有普通覆盖或版本声明提示",
            Self::NoEvidence => "未发现可用证据",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleCode {
    UnhandledException,
    AccessViolationException,
    OutOfMemoryException,
    DiskReadException,
    IllegalInstructionException,
    StackBufferOverrunException,
    FatalCrashSignal,
    ScriptSystemError,
    CreateBuildingAutoPlaced,
    UnsetScriptVariable,
    OrphanedEvent,
    IncompatibleModifierType,
    DuplicateDefinition,
    DatabaseOverrideNotice,
    ModVersionNotice,
    MissingDefinitionNotice,
    MapLocatorNotice,
    EncodingNotice,
    UnityException,
    GenericLogError,
}

impl Default for RuleCode {
    fn default() -> Self {
        Self::GenericLogError
    }
}

impl RuleCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnhandledException => "unhandled_exception",
            Self::AccessViolationException => "access_violation_exception",
            Self::OutOfMemoryException => "out_of_memory_exception",
            Self::DiskReadException => "disk_read_exception",
            Self::IllegalInstructionException => "illegal_instruction_exception",
            Self::StackBufferOverrunException => "stack_buffer_overrun_exception",
            Self::FatalCrashSignal => "fatal_crash_signal",
            Self::ScriptSystemError => "script_system_error",
            Self::CreateBuildingAutoPlaced => "create_building_auto_placed",
            Self::UnsetScriptVariable => "unset_script_variable",
            Self::OrphanedEvent => "orphaned_event",
            Self::IncompatibleModifierType => "incompatible_modifier_type",
            Self::DuplicateDefinition => "duplicate_definition",
            Self::DatabaseOverrideNotice => "database_override_notice",
            Self::ModVersionNotice => "mod_version_notice",
            Self::MissingDefinitionNotice => "missing_definition_notice",
            Self::MapLocatorNotice => "map_locator_notice",
            Self::EncodingNotice => "encoding_notice",
            Self::UnityException => "unity_exception",
            Self::GenericLogError => "generic_log_error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogFile {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: String,
    pub kind: String,
    pub from_crash_bundle: bool,
    pub error_count: usize,
    #[serde(default)]
    pub role: LogRole,
    #[serde(default)]
    pub process_scope: ProcessScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashBundle {
    pub directory: PathBuf,
    pub name: String,
    pub modified: String,
    pub exception_path: Option<PathBuf>,
    pub meta_path: Option<PathBuf>,
    pub minidump_path: Option<PathBuf>,
    pub log_paths: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EvidenceKind {
    Exception,
    DatabaseOverride,
    ScriptError,
    LogError,
}

impl EvidenceKind {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Exception => "检测到未处理的游戏崩溃",
            Self::DatabaseOverride => "Mod 数据库定义覆盖",
            Self::ScriptError => "疑似 Mod 脚本错误",
            Self::LogError => "日志中检测到错误",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateMatch {
    pub entry: crate::contracts::ModEntry,
    pub reasons: Vec<MatchReason>,
    pub confidence: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum MatchReason {
    File(String),
    ArchiveEntry(String),
    ModPath,
    ArchivePath,
    ModId,
    FolderName,
    ModName,
}

impl MatchReason {
    pub(crate) fn description(&self) -> String {
        match self {
            Self::File(path) => format!("脚本文件命中 {path}"),
            Self::ArchiveEntry(path) => format!("压缩包条目命中 {path}"),
            Self::ModPath => "日志引用了 Mod 实际路径".into(),
            Self::ArchivePath => "日志引用了 Mod 压缩包路径".into(),
            Self::ModId => "日志引用了 Mod 标识".into(),
            Self::FolderName => "日志引用了 Mod 文件夹".into(),
            Self::ModName => "日志出现 Mod 名称".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRef {
    pub path: PathBuf,
    pub line: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordEvidence {
    pub id: String,
    pub kind: EvidenceKind,
    pub path: PathBuf,
    pub excerpt: String,
    /// Script locations that point at the problem, `path:line` when known.
    pub sources: Vec<String>,
    pub candidates: Vec<CandidateMatch>,
    #[serde(default)]
    pub code: RuleCode,
    #[serde(default)]
    pub strength: EvidenceStrength,
    #[serde(default)]
    pub severity: FindingSeverity,
    #[serde(default)]
    pub is_crash: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub recommendation: String,
    /// 1-based line of the primary log/exception file.
    #[serde(default)]
    pub line: usize,
    /// Every independent file/line that carried this evidence.
    #[serde(default)]
    pub files: Vec<EvidenceRef>,
    /// Deduplicated occurrences (mirrors across logs count once).
    #[serde(default)]
    pub occurrences: usize,
    /// Other independent evidence IDs that point at the same location/fault.
    #[serde(default)]
    pub corroborated_by: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrashRecord {
    pub directory: Option<PathBuf>,
    pub name: String,
    pub modified: String,
    pub logs: Vec<LogFile>,
    #[serde(default)]
    pub kind: RecordKind,
    #[serde(default)]
    pub has_crash_artifact: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanScope {
    pub files_discovered: usize,
    pub files_in_scope: usize,
    pub files_scanned: usize,
    pub files_skipped: usize,
    pub files_truncated: usize,
    pub files_unreadable: usize,
    pub files_historical: usize,
    pub bytes_read: u64,
    pub max_bytes_per_file: u64,
    pub max_files: usize,
    pub max_findings: usize,
    pub findings_truncated: bool,
    pub tail_relative_line_numbers: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashContext {
    pub code: Option<String>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub timestamp: Option<String>,
    pub app_name: Option<String>,
    pub app_version: Option<String>,
    pub directory: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordNotice {
    #[serde(default)]
    pub code: RuleCode,
    pub path: PathBuf,
    #[serde(default)]
    pub line: usize,
    pub summary: String,
    pub recommendation: String,
    #[serde(default)]
    pub severity: FindingSeverity,
    #[serde(default)]
    pub strength: EvidenceStrength,
    #[serde(default)]
    pub mod_names: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupplementSource {
    ModIndex,
    RuntimeDiff,
    Troubleshooting,
    #[default]
    Unknown,
}

impl SupplementSource {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::ModIndex => "Mod 索引",
            Self::RuntimeDiff => "运行差异",
            Self::Troubleshooting => "排障",
            Self::Unknown => "补充分析",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisSupplement {
    pub source: SupplementSource,
    pub code: String,
    pub title: String,
    pub summary: String,
    pub recommendation: String,
    pub strength: EvidenceStrength,
    pub severity: FindingSeverity,
    pub is_crash: bool,
    pub files: Vec<EvidenceRef>,
    pub mod_ids: Vec<String>,
    pub mod_names: Vec<String>,
    pub dedupe_key: String,
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RecordAnalysis {
    pub evidence: Vec<RecordEvidence>,
    pub unreadable: Vec<(PathBuf, String)>,
    pub skipped_logs: usize,
    pub truncated_logs: usize,
    #[serde(default)]
    pub record_kind: RecordKind,
    #[serde(default)]
    pub verdict: AnalysisVerdict,
    #[serde(default)]
    pub has_crash_artifact: bool,
    #[serde(default)]
    pub has_direct_crash: bool,
    #[serde(default)]
    pub insufficient_evidence: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub recommendations: Vec<String>,
    #[serde(default)]
    pub scope: ScanScope,
    #[serde(default)]
    pub crash: Option<CrashContext>,
    #[serde(default)]
    pub advisories: Vec<RecordNotice>,
    #[serde(default)]
    pub historical_evidence: Vec<RecordEvidence>,
    #[serde(default)]
    pub supplements: Vec<AnalysisSupplement>,
}

/// A cached analysis together with the fingerprint it was computed from.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedAnalysis {
    pub fingerprint: u64,
    pub analysis: RecordAnalysis,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedGame {
    pub game_id: String,
    pub config_revision: String,
    pub built_at: String,
    pub roots: Vec<String>,
    pub mods: Vec<IndexedMod>,
    pub diagnostics: Vec<ModIssue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedMod {
    pub mod_id: String,
    pub name: String,
    pub source: ModSource,
    pub enabled: bool,
    pub order: usize,
    pub dir_path: Option<PathBuf>,
    pub archive_path: Option<PathBuf>,
    pub supported_version: String,
    pub dependencies: Vec<String>,
    pub replace_paths: Vec<String>,
    pub workshop_id: Option<String>,
    pub files: Vec<IndexedFile>,
    pub diagnostics: Vec<ModIssue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedFile {
    pub relative_path: String,
    pub size: u64,
    pub mtime: Option<i64>,
    pub fingerprint: String,
    pub archive: bool,
    pub definitions: Vec<Definition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    pub database: String,
    pub key: String,
    pub kind: String,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModIssueKind {
    DuplicateDefinition,
    ReplacePathConflict,
    MissingDependency,
    UnknownReference,
    SyntaxError,
    PathEscape,
    VersionMismatch,
    OverrideNotice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModIssue {
    pub kind: ModIssueKind,
    pub severity: FindingSeverity,
    pub mod_ids: Vec<String>,
    pub path: Option<String>,
    pub line: Option<usize>,
    pub summary: String,
    pub evidence: Vec<String>,
}
