//! Pure whitelist and protection policy for developer artifact cleanup.
//!
//! This module never checks out sources and only plans removals in the single
//! registered preview directory. Running previews, rollback (current/previous),
//! pending builds, snapshots, backups and isolated dev data are never
//! candidates. Any unverifiable state fails closed.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crate::paths::Context;
use crate::preview;

const PREVIEW_PREFIX: &str = "pdxnext-rust-preview-";
const PREVIEW_SUFFIX: &str = ".exe";
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// The answer to "which exact preview executables are running right now?".
/// `Unavailable` is deliberately distinct from an empty set: cleanup refuses
/// to run when the process check itself failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunningPreviews {
    Names(BTreeSet<String>),
    Unavailable(String),
}

impl RunningPreviews {
    fn checked_names(&self) -> Result<BTreeSet<String>, String> {
        match self {
            Self::Names(names) => Ok(names
                .iter()
                .map(|name| name.trim().to_ascii_lowercase())
                .collect()),
            Self::Unavailable(reason) => Err(format!(
                "cannot verify running previews: {reason}; cleanup refused"
            )),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub(super) path: PathBuf,
    pub(super) is_dir: bool,
}

impl Candidate {
    fn preview_key(&self) -> Option<String> {
        if self.is_dir {
            return None;
        }
        self.path
            .file_name()
            .and_then(OsStr::to_str)
            .map(str::to_ascii_lowercase)
    }
}

/// One fully validated cleanup plan. The policy functions are deterministic
/// for a given filesystem tree, preview state and process snapshot.
#[derive(Clone, Debug)]
pub(super) struct Plan {
    pub(super) root: PathBuf,
    pub(super) candidates: Vec<Candidate>,
}

/// Result of a dry run or an apply pass. Dry runs never mutate the tree.
#[derive(Clone, Debug, Default)]
pub(super) struct Report {
    pub(super) apply: bool,
    pub(super) planned: Vec<PathBuf>,
    pub(super) removed: Vec<PathBuf>,
    pub(super) skipped: Vec<PathBuf>,
    pub(super) failures: Vec<(PathBuf, String)>,
}

/// Parse only names `preview::publish` generates into (timestamp, counter).
/// The base name has counter zero; collision names carry a positive counter.
/// Arbitrary names and non-ASCII shapes are not owned artifacts.
fn preview_order(name: &OsStr) -> Option<(String, u32)> {
    let name = name.to_str()?;
    let stem = name
        .strip_prefix(PREVIEW_PREFIX)
        .and_then(|rest| rest.strip_suffix(PREVIEW_SUFFIX))?;
    if !stem.is_ascii() || stem.len() < 15 {
        return None;
    }
    if !valid_timestamp(&stem.as_bytes()[..15]) {
        return None;
    }
    let stamp = stem[..15].to_string();
    if stem.len() == 15 {
        return Some((stamp, 0));
    }
    let counter = stem[15..].strip_prefix('-')?;
    if counter.is_empty()
        || counter.len() > 6
        || counter.starts_with('0')
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    counter.parse::<u32>().ok().map(|value| (stamp, value))
}

pub(super) fn is_preview_name(name: &OsStr) -> bool {
    preview_order(name).is_some()
}

fn valid_timestamp(bytes: &[u8]) -> bool {
    if bytes.len() != 15 || bytes[8] != b'-' {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if index == 8 {
            continue;
        }
        if !byte.is_ascii_digit() {
            return false;
        }
    }
    let number = |start: usize, end: usize| -> u32 {
        bytes[start..end]
            .iter()
            .fold(0_u32, |value, digit| value * 10 + u32::from(digit - b'0'))
    };
    let year = number(0, 4);
    let month = number(4, 6);
    let day = number(6, 8);
    let hour = number(9, 11);
    let minute = number(11, 13);
    let second = number(13, 15);
    (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 59
}

fn normalize_preview_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    is_preview_name(OsStr::new(&lower)).then_some(lower)
}

/// Load preview state without silently treating a corrupt file as an empty
/// state. A missing state file still uses the newest-two fallback; an existing
/// file with invalid UTF-8/JSON or wrong live field types refuses cleanup.
pub(super) fn load_state(context: &Context) -> Result<preview::State, String> {
    let path = context.state_file();
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(preview::State::default());
        }
        Err(error) => return Err(format!("inspect preview state {}: {error}", path.display())),
    };
    if metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
        return Err(format!("preview state {} is a link or reparse point", path.display()));
    }
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("read preview state {}: {error}", path.display()))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| format!("preview state {} is not UTF-8: {error}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("parse preview state {}: {error}", path.display()))?;
    if !value.is_object() {
        return Err(format!("preview state {} must be a JSON object", path.display()));
    }
    let name = |key: &str| -> Result<Option<String>, String> {
        match value.get(key) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(format!(
                "preview state field {key} in {} must be a string or null",
                path.display()
            )),
        }
    };
    let history = match value.get("history") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str().map(str::to_string).ok_or_else(|| {
                    format!("preview state history in {} contains a non-string", path.display())
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return Err(format!(
                "preview state history in {} must be an array or null",
                path.display()
            ));
        }
    };
    Ok(preview::State {
        current: name("current")?,
        previous: name("previous")?,
        history,
        pending: name("pending")?,
    })
}

/// Validate every live reference in the preview state. `history` is an audit
/// trail and is deliberately excluded: treating every historical current as
/// protected would make old previews effectively permanent. A malformed live
/// reference refuses the run before any path is inspected for removal.
pub(super) fn state_names(state: &preview::State) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for value in state
        .current
        .iter()
        .chain(state.previous.iter())
        .chain(state.pending.iter())
    {
        let Some(key) = normalize_preview_name(value) else {
            return Err(format!("refusing unsafe preview state name: {value:?}"));
        };
        names.insert(key);
    }
    Ok(names)
}

/// Parse the two-column (or wider) CSV emitted by `tasklist /FO CSV /NH`.
/// Only preview image names are retained. A malformed row is an error rather
/// than silently implying that no preview is running.
pub(super) fn parse_tasklist(text: &str) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let mut saw_row = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // The full table is requested, so an INFO-only line means the probe
        // returned no rows; never treat that as proof that nothing is running.
        if line.starts_with("INFO:") {
            return Err("tasklist returned only an informational message".to_string());
        }
        let fields = parse_csv_row(line)?;
        if fields.len() < 2 || fields[1].is_empty() || !fields[1].chars().all(|ch| ch.is_ascii_digit()) {
            if fields.len() >= 2 && fields[0].eq_ignore_ascii_case("Image Name") {
                saw_row = true;
                continue;
            }
            return Err("tasklist returned a row without a numeric PID".to_string());
        }
        saw_row = true;
        if let Some(name) = normalize_preview_name(fields[0].trim()) {
            names.insert(name);
        }
    }
    if !saw_row {
        return Err("tasklist returned no process rows".to_string());
    }
    Ok(names)
}

fn parse_csv_row(line: &str) -> Result<Vec<String>, String> {
    let mut fields = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        if chars.next() != Some('"') {
            return Err("tasklist returned an unquoted CSV field".to_string());
        }
        let mut field = String::new();
        loop {
            match chars.next() {
                Some('"') => {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        break;
                    }
                }
                Some(ch) => field.push(ch),
                None => return Err("tasklist returned an unterminated CSV field".to_string()),
            }
        }
        fields.push(field);
        match chars.next() {
            Some(',') => continue,
            None => break,
            Some(_) => return Err("tasklist returned trailing data after a CSV field".to_string()),
        }
    }
    Ok(fields)
}

fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn is_plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|metadata| {
            metadata.file_type().is_file()
                && !metadata.file_type().is_symlink()
                && !is_reparse_point(&metadata)
        })
        .unwrap_or(false)
}

/// Resolve the only registered preview directory. Missing directory is an
/// empty clean; an existing link/reparse point or a parent junction that makes
/// it resolve anywhere outside `<canonical root>/local-artifacts/preview` is a
/// hard refusal before any candidate is produced.
fn registered_preview_dir(context: &Context) -> Result<Option<PathBuf>, String> {
    let directory = context.preview_dir();
    let metadata = match std::fs::symlink_metadata(&directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("inspect preview directory {}: {error}", directory.display())),
    };
    if metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
        return Err("preview directory is a link or reparse point; cleanup refused".to_string());
    }
    let root = std::fs::canonicalize(&context.root)
        .map_err(|error| format!("resolve cleanup root {}: {error}", context.root.display()))?;
    let actual = std::fs::canonicalize(&directory)
        .map_err(|error| format!("resolve preview directory {}: {error}", directory.display()))?;
    let expected = root.join("local-artifacts").join("preview");
    if !same_path(&comparable(&actual), &comparable(&expected)) {
        return Err("preview directory resolves outside the registered local-artifacts/preview directory; cleanup refused".to_string());
    }
    Ok(Some(directory))
}

/// Build the whitelist plan. Protected previews are omitted rather than
/// listed, and a failed process probe refuses the whole run.
pub(super) fn plan(
    context: &Context,
    state: &preview::State,
    running: &RunningPreviews,
) -> Result<Plan, String> {
    let running = running.checked_names()?;
    let protected_state_names = state_names(state)?;

    let mut previews: Vec<((String, u32), String, PathBuf)> = Vec::new();
    if let Some(preview_dir) = registered_preview_dir(context)? {
        let entries = std::fs::read_dir(&preview_dir)
            .map_err(|error| format!("read preview directory {}: {error}", preview_dir.display()))?;
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name();
            let Some(order) = preview_order(&name) else {
                continue;
            };
            let Some(key) = name.to_str().map(str::to_ascii_lowercase) else {
                continue;
            };
            let path = entry.path();
            if is_plain_file(&path) {
                previews.push((order, key, path));
            }
        }
    }
    previews.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });

    let total = previews.len();
    let mut candidates = Vec::new();
    for (index, (_, key, path)) in previews.into_iter().enumerate() {
        let is_kept_newest = total - index <= 2;
        if is_kept_newest || protected_state_names.contains(&key) || running.contains(&key) {
            continue;
        }
        candidates.push(Candidate {
            path,
            is_dir: false,
        });
    }

    Ok(Plan {
        root: context.root.clone(),
        candidates,
    })
}

/// Immediately before any dry-run listing or removal, re-check the exact
/// whitelist shape, plain type, and canonical parent. A junction/reparse point
/// in any ancestor makes the canonical parent diverge from the owned tree and
/// is rejected. The plan's syntactic whitelist alone is never trusted for
/// deletion.
pub(super) fn assert_deletable(plan: &Plan, candidate: &Candidate) -> Result<(), String> {
    let refuse = |detail: &str| {
        Err(format!(
            "refusing to clean {}: {detail}",
            candidate.path.display()
        ))
    };
    if candidate.is_dir {
        return refuse("directory candidates are not in the registered preview whitelist");
    }
    let parts = relative_parts(&plan.root, &candidate.path).map_err(|detail| {
        format!("refusing to clean {}: {detail}", candidate.path.display())
    })?;
    let file_ok = parts.len() == 3
        && parts[0] == "local-artifacts"
        && parts[1] == "preview"
        && is_preview_name(OsStr::new(parts[2].as_str()));
    if !file_ok {
        return refuse("file is not in the registered preview whitelist");
    }
    if !is_plain_file(&candidate.path) {
        return refuse("file is missing, not a regular file, or is a reparse point");
    }
    let canonical_root = std::fs::canonicalize(&plan.root)
        .map_err(|error| format!("resolve cleanup root {}: {error}", plan.root.display()))?;
    let canonical_root = comparable(&canonical_root);
    let expected_parent = canonical_root.join("local-artifacts").join("preview");
    let parent = candidate
        .path
        .parent()
        .ok_or_else(|| "file has no parent".to_string())
        .map_err(|detail| format!("refusing to clean {}: {detail}", candidate.path.display()))?;
    // Both the parent and the candidate must resolve below the one canonical
    // directory. A junction at the preview directory fails here instead of
    // being followed into another directory.
    canonical_parent_is(parent, &expected_parent)
        .and_then(|()| canonical_path_is(&candidate.path, &expected_parent))
        .map_err(|detail| format!("refusing to clean {}: {detail}", candidate.path.display()))?;
    Ok(())
}

fn relative_parts(root: &Path, path: &Path) -> Result<Vec<String>, String> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| "path is outside the repository root".to_string())?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                let Some(part) = part.to_str() else {
                    return Err("path contains a non-UTF-8 component".to_string());
                };
                parts.push(part.to_string());
            }
            _ => return Err("path contains a traversal, root or prefix component".to_string()),
        }
    }
    if parts.is_empty() {
        return Err("path equals the repository root".to_string());
    }
    Ok(parts)
}

/// Compare path components, case-insensitively only on Windows. This avoids
/// the `target-other` sibling-prefix trap and drive-letter casing differences.
pub(super) fn is_strict_descendant(path: &Path, root: &Path) -> bool {
    let owned_path = comparable(path);
    let owned_root = comparable(root);
    let path: Vec<_> = owned_path.components().collect();
    let root: Vec<_> = owned_root.components().collect();
    if path.len() <= root.len() {
        return false;
    }
    path.iter().zip(root.iter()).all(|(left, right)| {
        #[cfg(windows)]
        {
            left.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
        }
        #[cfg(not(windows))]
        {
            left == right
        }
    })
}

/// Verify the candidate itself stays below the canonical parent already
/// checked above, even if it or an ancestor is a link.
fn canonical_path_is(path: &Path, allowed_root: &Path) -> Result<(), String> {
    let actual = std::fs::canonicalize(path)
        .map_err(|error| format!("resolve candidate {}: {error}", path.display()))?;
    let root = std::fs::canonicalize(allowed_root).map_err(|error| {
        format!("resolve allowed root {}: {error}", allowed_root.display())
    })?;
    if is_strict_descendant(&actual, &root) {
        Ok(())
    } else {
        Err(format!("candidate {} resolves outside the owned whitelist", path.display()))
    }
}

fn canonical_parent_is(parent: &Path, expected: &Path) -> Result<(), String> {
    let actual = std::fs::canonicalize(parent)
        .map_err(|error| format!("resolve parent {}: {error}", parent.display()))?;
    if same_path(&comparable(&actual), &comparable(expected)) {
        Ok(())
    } else {
        Err(format!(
            "parent {} resolves through a link outside the owned tree",
            parent.display()
        ))
    }
}

fn comparable(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy().eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// Validate every candidate before the first mutation, then remove only those
/// approved paths. A dry run validates and lists candidates without writing.
/// A preview that became current, previous, pending or running before removal is
/// skipped rather than followed or removed.
pub(super) fn execute<F>(
    context: &Context,
    plan: &Plan,
    apply: bool,
    mut probe: F,
) -> Result<Report, String>
where
    F: FnMut() -> RunningPreviews,
{
    let mut report = Report {
        apply,
        ..Report::default()
    };

    // Preflight the whole plan before touching any path.
    for candidate in &plan.candidates {
        assert_deletable(plan, candidate)?;
        report.planned.push(candidate.path.clone());
    }
    if !apply {
        return Ok(report);
    }

    // A fresh process check and fresh state are mandatory before mutation.
    let refreshed_running = probe().checked_names()?;
    state_names(&load_state(context)?)?;

    for candidate in &plan.candidates {
        if let Some(key) = candidate.preview_key() {
            let still_stale_in_state = match load_state(context).and_then(|state| state_names(&state)) {
                Ok(names) => !names.contains(&key),
                Err(_) => false,
            };
            let running_now = match probe().checked_names() {
                Ok(names) => names.contains(&key),
                Err(_) => true,
            };
            if !still_stale_in_state || running_now || refreshed_running.contains(&key) {
                report.skipped.push(candidate.path.clone());
                continue;
            }
        }

        // Re-check the allowed shape/type immediately before deletion, so a
        // file swapped for a link cannot redirect the removal.
        if let Err(error) = assert_deletable(plan, candidate) {
            report.failures.push((candidate.path.clone(), error));
            continue;
        }
        let result = std::fs::remove_file(&candidate.path);
        match result {
            Ok(()) => report.removed.push(candidate.path.clone()),
            Err(error) => report
                .failures
                .push((candidate.path.clone(), error.to_string())),
        }
    }
    Ok(report)
}
