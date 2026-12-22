use super::policy::{
    self, Candidate, Plan, Report, RunningPreviews,
};
use crate::paths::Context;
use crate::preview::State;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_base() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives below the repository root")
        .join("local-artifacts")
        .join("test-tmp")
}

fn temp_repo(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = temp_base().join(format!(
        "pdxnext-clean-tests-{}-{}-{stamp}-{id}",
        std::process::id(),
        label
    ));
    std::fs::create_dir_all(&root).expect("create test root");
    root
}

struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, body: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent");
    }
    std::fs::write(path, body).expect("write fixture file");
}

fn preview_name(stamp: &str, counter: Option<u32>) -> String {
    match counter {
        Some(counter) => format!("pdxnext-rust-preview-{stamp}-{counter}.exe"),
        None => format!("pdxnext-rust-preview-{stamp}.exe"),
    }
}

fn context(root: &Path) -> Context {
    Context::new(root, 2, false)
}

fn running(names: &[&str]) -> RunningPreviews {
    RunningPreviews::Names(names.iter().map(|name| name.to_string()).collect())
}

fn planned(report: &Report) -> BTreeSet<String> {
    report
        .planned
        .iter()
        .map(|path| path.file_name().and_then(|name| name.to_str()).unwrap_or("").to_string())
        .collect()
}


/// Vary the process answer between the planning probe and the execution
/// re-check. Called once, the first answer is returned; called again during
/// apply, a different answer proves started previews are never deleted.
fn probing<'a>(
    calls: &'a std::cell::Cell<usize>,
    answers: &'a [&'static str],
) -> impl FnMut() -> RunningPreviews + 'a {
    move || {
        let index = calls.get();
        calls.set(index + 1);
        match answers.get(index).copied() {
            Some(name) => running(&[name]),
            None => RunningPreviews::Names(BTreeSet::new()),
        }
    }
}

#[test]
fn is_strict_descendant_compares_components_not_string_prefixes() {
    let repo = Path::new("repo");
    assert!(policy::is_strict_descendant(&repo.join("target").join("debug"), repo));
    assert!(policy::is_strict_descendant(&repo.join("target").join("debug").join("incremental"), &repo.join("target")));
    assert!(!policy::is_strict_descendant(&repo.join("target-other").join("debug"), &repo.join("target")));
    assert!(!policy::is_strict_descendant(repo, repo));
    assert!(!policy::is_strict_descendant(Path::new("repo2"), repo));
    assert!(!policy::is_strict_descendant(&repo.join("other").join("debug"), &repo.join("target")));
}
#[test]
fn preview_names_accept_only_generator_shape() {
    assert!(policy::is_preview_name(std::ffi::OsStr::new("pdxnext-rust-preview-20261219-115056.exe")));
    assert!(policy::is_preview_name(std::ffi::OsStr::new("pdxnext-rust-preview-20261219-115056-1.exe")));
    assert!(policy::is_preview_name(std::ffi::OsStr::new("pdxnext-rust-preview-20261219-115056-123456.exe")));
    for rejected in [
        "pdxnext-rust-preview.exe",
        "pdxnext-rust-preview-115056.exe",
        "pdxnext-rust-preview-20261219-115056.txt",
        "pdxnext-rust-preview-20261219-115056.dll",
        "pdxnext-rust-preview-20261219-115056-0.exe",
        "pdxnext-rust-preview-20261219-115056-01.exe",
        "pdxnext-rust-preview-20261219-115056-1-2.exe",
        "pdxnext-rust-preview-20261319-115056.exe",
        "pdxnext-rust-preview-20261219-240056.exe",
        "pdxnext-rust-preview-20261219-115056.EXE",
        "other-pdxnext-rust-preview-20261219-115056.exe",
        "pdxnext-rust-preview-20261219-115056 (1).exe",
        "pdxnext-rust-preview-2026121-115056.exe",
        "pdxnext-rust-preview-20261219-115056-1000000.exe",
        "pdxnext-rust-preview-20261219-115056-1.exe.exe",
        "pdxnext-rust-preview-20261219-115056 .exe",
        "pdxnext-rust-preview-20261219-11505\u{fffd}.exe",
    ] {
        assert!(!policy::is_preview_name(std::ffi::OsStr::new(rejected)), "accepted {rejected:?}");
    }
}

#[test]
fn tasklist_parser_requires_evidence() {
    for empty in ["", "INFO: No tasks are running which match the specified criteria."] {
        assert!(policy::parse_tasklist(empty).is_err(), "no rows must not look like proof of absence");
    }
    for bad in [
        "garbage",
        "INFO: printer unavailable",
        "\"pdxnext-rust-preview-20261219-115056.exe\",\"not-a-pid\"",
        "\"unterminated",
        "\"pdxnext-rust-preview-20261219-115056.exe\",\"123\",\"Console\",\"1\",\"10 K\" trailing",
        "not-csv,123",
    ] {
        assert!(policy::parse_tasklist(bad).is_err(), "accepted malformed table {bad:?}");
    }
    let table = concat!(
        "\"Image Name\",\"PID\",\"Session Name\",\"Session#\",\"Mem Usage\"\n",
        "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\n",
        "\"explorer.exe\",\"4242\",\"Console\",\"1\",\"10,000 K\"\n",
        "\"pdxnext-rust-preview-20261219-115056.EXE\",\"5151\",\"Console\",\"1\",\"47,000 K\"\n",
        "\"pdxnext-rust-preview-20261219-115056-2.exe\",\"5252\",\"Console\",\"1\",\"47,000 K\"\n",
        "\"not-pdxnext-rust-preview-20261219-115056.exe\",\"5353\",\"Console\",\"1\",\"1 K\"\n",
        "\"pdxnext-rust-preview-fake.exe\",\"5454\",\"Console\",\"1\",\"1 K\"\n",
    );
    let names = policy::parse_tasklist(table).expect("parse a realistic full table");
    assert_eq!(names.len(), 2);
    assert!(names.contains("pdxnext-rust-preview-20261219-115056.exe"));
    assert!(names.contains("pdxnext-rust-preview-20261219-115056-2.exe"));
}

#[test]
fn dry_run_lists_only_stale_and_never_writes() {
    let root = temp_repo("dry-run");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    let stamps = [
        "20260101-010101", "20260102-010101", "20260103-010101",
        "20260104-010101", "20260105-010101", "20260106-010101",
    ];
    for stamp in stamps {
        write(&previews.join(preview_name(stamp, None)), stamp.as_bytes());
    }
    write(&previews.join("pdxnext-rust-preview-20261340-115056.exe"), b"lookalike");
    write(&previews.join("pdxnext-rust-preview-fake.exe"), b"arbitrary");
    write(&previews.join("notes.txt"), b"user notes");
    write(&context.target_dir().join("debug").join("incremental").join("cache.bin"), b"cargo");
    write(&context.target_dir().join("release").join("incremental").join("cache.bin"), b"cargo");
    write(&root.join("xtask").join("target").join("debug").join("xtask.exe"), b"xtask");
    write(&root.join("local-artifacts").join("dev-data").join("settings.json"), b"keep");
    write(&root.join("src").join("snapshot-marker.rs"), "fn 中文() {}\n".as_bytes());

    let state = State {
        current: Some(preview_name(stamps[4], None)),
        previous: Some(preview_name(stamps[3], None)),
        pending: Some(preview_name(stamps[2], None)),
        history: vec![preview_name(stamps[1], None)],
    };
    let before = walk(&root);
    let calls = std::cell::Cell::new(0);
    let mut probe = probing(&calls, &[]);
    let plan = policy::plan(&context, &state, &probe()).expect("plan");
    let report = policy::execute(&context, &plan, false, &mut probe).expect("dry run");

    assert_eq!(report.planned.len(), 2, "only two stale previews are in the registered preview dir: {:?}", report.planned);
    assert!(report.planned.contains(&previews.join(preview_name(stamps[0], None))));
    assert!(report.planned.contains(&previews.join(preview_name(stamps[1], None))));
    assert!(!report.planned.contains(&context.target_dir().join("debug").join("incremental")));
    assert!(!report.planned.contains(&context.target_dir().join("release").join("incremental")));
    assert!(!report.planned.contains(&root.join("xtask").join("target")));
    assert!(!report.planned.contains(&previews.join("pdxnext-rust-preview-20261340-115056.exe")));
    assert!(!report.planned.contains(&previews.join("pdxnext-rust-preview-fake.exe")));
    assert!(report.removed.is_empty());
    assert!(report.failures.is_empty());
    assert_eq!(walk(&root), before, "dry run must not create or remove anything");
}

/// Full path plus bytes for every regular file; directories have empty bytes.
fn walk(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    fn visit(base: &Path, path: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(path) else { return; };
        for entry in entries.filter_map(Result::ok) {
            let child = entry.path();
            let kind = entry.file_type().expect("entry type");
            let bytes = if kind.is_file() {
                std::fs::read(&child).expect("read fixture bytes")
            } else {
                Vec::new()
            };
            out.push((child.strip_prefix(base).expect("relative").to_path_buf(), bytes));
            if kind.is_dir() && !kind.is_symlink() {
                visit(base, &child, out);
            }
        }
    }
    visit(root, root, &mut out);
    out.sort_by(|left, right| left.0.cmp(&right.0));
    out
}

#[test]
fn pending_current_previous_and_running_are_protected_history_is_not() {
    let root = temp_repo("protected");
    let guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    let stamps = [
        "20260101-010101", "20260102-010101", "20260103-010101",
        "20260104-010101", "20260105-010101", "20260106-010101",
        "20260107-010101",
    ];
    for stamp in stamps {
        write(&previews.join(preview_name(stamp, None)), stamp.as_bytes());
    }
    let state = State {
        current: Some(preview_name(stamps[6], None)),
        previous: Some(preview_name(stamps[0], None)),
        pending: Some(preview_name(stamps[1], None)),
        history: vec![preview_name(stamps[2], None)],
    };
    let running_name = preview_name("20260103-010101", Some(2));
    write(&previews.join(&running_name), b"running");
    let plan = policy::plan(&context, &state, &running(&[&running_name])).expect("plan");
    let names = planned(&policy::execute(&context, &plan, false, || running(&[])).unwrap());
    assert!(!names.contains(&running_name), "running preview planned");
    for protected in [stamps[0], stamps[1], stamps[6]] {
        assert!(!names.contains(&preview_name(protected, None)), "live state reference planned: {protected}");
    }
    assert!(names.contains(&preview_name(stamps[2], None)), "history-only entries must not block cleanup");
    assert!(names.contains(&preview_name(stamps[3], None)));
    // Only the newest two previews (stamps[5] and the current stamps[6])
    // survive the newest-two quota; stamps[4] is the third newest.
    assert!(names.contains(&preview_name(stamps[4], None)));
    assert!(!names.contains(&preview_name(stamps[5], None)));

    let plan_running = policy::plan(&context, &state, &running(&[&preview_name(stamps[3], None)])).unwrap();
    let running_names = planned(&policy::execute(&context, &plan_running, false, || running(&[])).unwrap());
    assert!(!running_names.contains(&preview_name(stamps[3], None)));
    assert!(running_names.contains(&preview_name(stamps[2], None)));
    assert!(running_names.contains(&preview_name(stamps[4], None)));
    drop(guard);
}

#[test]
fn a_preview_promoted_to_rollback_after_planning_is_skipped_and_not_deleted() {
    let root = temp_repo("rollback-race");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    for stamp in ["20260101-010101", "20260102-010101", "20260103-010101", "20260104-010101"] {
        write(&previews.join(preview_name(stamp, None)), b"old");
    }
    let state_path = context.state_file();
    write(
        &state_path,
        br#"{"current":"pdxnext-rust-preview-20260104-010101.exe","previous":"pdxnext-rust-preview-20260103-010101.exe","pending":null,"history":[]}"#,
    );
    let old = preview_name("20260101-010101", None);
    let kept = preview_name("20260102-010101", None);
    let dry_calls = std::cell::Cell::new(0);
    let mut dry_probe = probing(&dry_calls, &[]);
    let dry_state = State::load(&context);
    let plan = policy::plan(&context, &dry_state, &dry_probe()).expect("plan sees old rollback pair stale");
    assert!(planned(&policy::execute(&context, &plan, false, &mut dry_probe).unwrap()).contains(&old));

    write(
        &state_path,
        br#"{"current":"pdxnext-rust-preview-20260102-010101.exe","previous":"pdxnext-rust-preview-20260101-010101.exe","pending":null,"history":[]}"#,
    );
    let apply_calls = std::cell::Cell::new(0);
    let mut apply_probe = probing(&apply_calls, &[]);
    let report = policy::execute(&context, &plan, true, &mut apply_probe).expect("apply rechecks state");
    assert!(report.removed.is_empty(), "a preview promoted to rollback must survive: {:?}", report.removed);
    assert_eq!(report.skipped.len(), 2, "both stale paths are now the rollback pair");
    assert!(previews.join(&old).is_file());
    assert!(previews.join(&kept).is_file());
    assert!(previews.join(preview_name("20260103-010101", None)).is_file());
    assert!(previews.join(preview_name("20260104-010101", None)).is_file());
}

#[test]
fn apply_removes_only_planned_and_keeps_user_data() {
    let root = temp_repo("apply");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    let stamps = ["20260101-010101", "20260102-010101", "20260103-010101", "20260104-010101", "20260105-010101"];
    for stamp in stamps {
        write(&previews.join(preview_name(stamp, None)), stamp.as_bytes());
    }
    let kept_state = previews.join("preview-state.json");
    write(&kept_state, br#"{"current":"pdxnext-rust-preview-20260105-010101.exe"}"#);
    let dev_data = context.dev_data_root().join("settings.json");
    write(&dev_data, "{\"secret\":\"用户数据\"}".as_bytes());
    write(&root.join("local-artifacts").join("src-snapshot-1").join("src").join("a.rs"), b"snapshot");
    write(&root.join("local-artifacts").join("edit-backups").join("a.bak"), b"backup");
    write(&context.target_dir().join("debug").join("incremental").join("cache.bin"), b"cache");
    write(&context.target_dir().join("release").join("incremental").join("cache.bin"), b"cache");
    write(&context.target_dir().join("debug").join("pdxnext-rust.exe"), b"release binary");
    write(&context.target_dir().join("debug").join("deps").join("lib.rlib"), b"dep");

    let state = State { current: Some(preview_name(stamps[4], None)), ..State::default() };
    let calls = std::cell::Cell::new(0);
    let mut probe = probing(&calls, &[]);
    let plan = policy::plan(&context, &state, &probe()).expect("plan");
    let report = policy::execute(&context, &plan, true, &mut probe).expect("apply");
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.planned.len(), 3);
    assert_eq!(report.removed.len(), 3);
    for name in &[stamps[0], stamps[1], stamps[2]] {
        assert!(!previews.join(preview_name(name, None)).exists());
    }
    for name in &[stamps[3], stamps[4]] {
        assert!(previews.join(preview_name(name, None)).is_file());
    }
    assert!(kept_state.is_file());
    assert_eq!(std::fs::read(&dev_data).unwrap(), "{\"secret\":\"用户数据\"}".as_bytes());
    assert!(root.join("local-artifacts").join("src-snapshot-1").join("src").join("a.rs").is_file());
    assert!(root.join("local-artifacts").join("edit-backups").join("a.bak").is_file());
    assert!(context.target_dir().join("debug").join("incremental").join("cache.bin").is_file(), "cargo incremental cache is not a candidate");
    assert!(context.target_dir().join("release").join("incremental").join("cache.bin").is_file());
    assert!(context.target_dir().join("debug").join("pdxnext-rust.exe").is_file());
    assert!(context.target_dir().join("debug").join("deps").join("lib.rlib").is_file());
}

#[test]
fn unverifiable_probe_refuses_dry_run_and_apply() {
    let root = temp_repo("probe-refusal");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    for stamp in ["20260101-010101", "20260102-010101", "20260103-010101"] {
        write(&previews.join(preview_name(stamp, None)), b"old");
    }
    let failed = RunningPreviews::Unavailable("synthetic failure".into());
    assert!(policy::plan(&context, &State::default(), &failed).is_err());
    let state = State::default();
    let plan = policy::plan(&context, &state, &running(&[])).unwrap();
    assert!(policy::execute(&context, &plan, true, || failed.clone()).is_err());
    assert!(previews.join(preview_name("20260101-010101", None)).is_file(), "refused apply must not remove anything");
    assert!(previews.join(preview_name("20260102-010101", None)).is_file());
    assert!(previews.join(preview_name("20260103-010101", None)).is_file());
}

#[test]
fn a_preview_that_starts_between_plan_and_apply_is_skipped() {
    let root = temp_repo("race");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    for stamp in ["20260101-010101", "20260102-010101", "20260103-010101", "20260104-010101"] {
        write(&previews.join(preview_name(stamp, None)), b"old");
    }
    let plan = policy::plan(&context, &State::default(), &running(&[])).unwrap();
    let old = preview_name("20260101-010101", None);
    let report = policy::execute(&context, &plan, true, || running(&[&old])).unwrap();
    assert!(previews.join(&old).is_file(), "newly running preview must survive");
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.skipped, vec![previews.join(&old)]);
    let second = preview_name("20260102-010101", None);
    assert_eq!(report.removed, vec![previews.join(&second)]);
    assert!(!previews.join(&second).exists());
}

#[test]
fn corrupt_state_path_shapes_refuse_the_whole_run() {
    for bad in ["../outside.exe", "C:\\outside.exe", "pdxnext-rust-preview-20261219-115056.exe:stream", "not-a-preview"] {
        let root = temp_repo("state-shape");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        let previews = context.preview_dir();
        for stamp in ["20260101-010101", "20260102-010101", "20260103-010101"] {
            write(&previews.join(preview_name(stamp, None)), b"old");
        }
        let state = State { current: Some(bad.into()), ..State::default() };
        let result = policy::plan(&context, &state, &running(&[]));
        assert!(result.is_err(), "state name {bad:?} must refuse");
        assert!(previews.join(preview_name("20260101-010101", None)).is_file());
    }
}

#[test]
fn dry_run_rejects_a_malformed_state_name_in_either_live_field() {
    let root = temp_repo("state-live-fields");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    for stamp in ["20260101-010101", "20260102-010101", "20260103-010101"] {
        write(&previews.join(preview_name(stamp, None)), b"old");
    }
    let bad = "../outside.exe".to_string();
    let invalid_states = [
        State { current: Some(bad.clone()), ..State::default() },
        State { previous: Some(bad.clone()), ..State::default() },
        State { pending: Some(bad), ..State::default() },
    ];
    for state in invalid_states {
        assert!(policy::plan(&context, &state, &running(&[])).is_err());
        assert!(previews.join(preview_name("20260101-010101", None)).is_file());
    }
}

#[test]
fn corrupt_state_refuses_instead_of_dropping_rollback_protection() {
    let root = temp_repo("state-corrupt");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    for stamp in ["20260101-010101", "20260102-010101", "20260103-010101", "20260104-010101"] {
        write(&previews.join(preview_name(stamp, None)), b"old");
    }
    for corrupt in ["{not-json", "[]", "{\"current\":42}", "{\"previous\":[]}", "{\"history\":[1]}"] {
        write(&context.state_file(), corrupt.as_bytes());
        let result = policy::load_state(&context);
        assert!(result.is_err(), "corrupt state {corrupt:?} must refuse cleanup");
        assert!(policy::state_names(&State::default()).is_ok());
    }
    let invalid_utf8 = [0xFF, 0xFE, 0x00];
    write(&context.state_file(), &invalid_utf8);
    assert!(policy::load_state(&context).is_err());
    write(&context.state_file(), br#"{"current":"pdxnext-rust-preview-20260103-010101.exe","previous":"pdxnext-rust-preview-20260101-010101.exe"}"#);
    let state = policy::load_state(&context).expect("valid state");
    let plan = policy::plan(&context, &state, &running(&[])).expect("plan");
    let names = planned(&policy::execute(&context, &plan, false, || running(&[])).unwrap());
    assert!(!names.contains(&preview_name("20260101-010101", None)));
    assert!(!names.contains(&preview_name("20260103-010101", None)));
    assert!(names.contains(&preview_name("20260102-010101", None)));
}

#[test]
fn preview_dir_linked_through_a_parent_to_outside_is_rejected() {
    let root = temp_repo("parent-link");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let outside = temp_base().join(format!(
        "pdxnext-clean-parent-outside-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _outside_guard = RemoveOnDrop(outside.clone());
    let outside_previews = outside.join("preview");
    let old = preview_name("20260101-010101", None);
    write(&outside_previews.join(&old), b"outer");
    // Simulate a parent artifact directory resolving elsewhere by passing a
    // Context whose root's local-artifacts path is a link. On Windows without
    // link privilege, exercise the canonical comparison directly.
    let artifacts = context.artifacts_dir();
    let link_ok = {
        #[cfg(windows)]
        { std::os::windows::fs::symlink_dir(&outside, &artifacts).is_ok() }
        #[cfg(not(windows))]
        { std::os::unix::fs::symlink(&outside, &artifacts).is_ok() }
    };
    if link_ok {
        let result = policy::plan(&context, &State::default(), &running(&[]));
        assert!(result.is_err(), "a parent link must not make outside previews candidates");
    }
    assert!(outside_previews.join(&old).is_file());
    // Component-level canonical comparison itself rejects sibling names and
    // same-depth paths that string-prefix checks would accept.
    assert!(!policy::is_strict_descendant(Path::new("y:/repo/local-artifacts-other/preview/a.exe"), Path::new("y:/repo/local-artifacts/preview")));
}
#[test]
fn whitelist_rejects_non_candidate_paths_even_if_forced_into_plan() {
    let root = temp_repo("forced");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    write(&root.join("local-artifacts").join("dev-data").join("settings.json"), b"keep");
    write(&context.target_dir().join("debug").join("incremental").join("cache.bin"), b"cache");
    write(&root.join("src").join("main.rs"), b"source");
    for path in [
        root.join("local-artifacts").join("preview"),
        root.join("local-artifacts").join("dev-data"),
        context.target_dir().join("debug"),
        context.target_dir().join("debug").join("incremental"),
        context.target_dir(),
        root.join("target"),
        root.join("xtask").join("target"),
        root.join("src"),
        root.join("local-artifacts").join("edit-backups"),
        root.join("local-artifacts").join("src-snapshot-1"),
        root.join("local-artifacts").join("preview").join("pdxnext-rust-preview-fake.exe"),
    ] {
        let plan = Plan { root: root.clone(), candidates: vec![Candidate { path, is_dir: true }] };
        assert!(policy::assert_deletable(&plan, plan.candidates.first().unwrap()).is_err());
    }
    for path in [
        root.join("src").join("main.rs"),
        root.join("local-artifacts").join("dev-data").join("settings.json"),
        previews_file(&root),
        context.target_dir().join("debug").join("pdxnext-rust.exe"),
    ] {
        let plan = Plan { root: root.clone(), candidates: vec![Candidate { path, is_dir: false }] };
        assert!(policy::assert_deletable(&plan, plan.candidates.first().unwrap()).is_err());
    }
    let plan = Plan {
        root: root.clone(),
        candidates: vec![Candidate {
            path: paths_with_dotdot(&root),
            is_dir: true,
        }],
    };
    assert!(policy::assert_deletable(&plan, plan.candidates.first().unwrap()).is_err());
}

fn previews_file(root: &Path) -> PathBuf {
    root.join("local-artifacts").join("preview").join("pdxnext-rust-preview-fake.exe")
}

fn paths_with_dotdot(root: &Path) -> PathBuf {
    root.join("target").join("debug").join("..").join("debug").join("incremental")
}

#[cfg(windows)]
#[test]
fn preview_dir_junction_outside_the_registered_directory_is_rejected() {
    use std::os::windows::fs::symlink_dir;
    let root = temp_repo("junction");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let outside = temp_base().join(format!(
        "pdxnext-clean-outside-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _outside_guard = RemoveOnDrop(outside.clone());
    write(&outside.join("pdxnext-rust-preview-20260101-010101.exe"), b"outside preview");
    write(&outside.join("precious.bin"), b"must survive");
    std::fs::create_dir_all(context.artifacts_dir()).unwrap();
    // Creating a directory link needs Developer Mode or elevation. If the host
    // cannot create one, skip only this platform-specific assertion.
    if symlink_dir(&outside, context.preview_dir()).is_err() {
        return;
    }

    let planned_result = policy::plan(&context, &State::default(), &running(&[]));
    assert!(planned_result.is_err(), "a junction at the registered preview dir must fail closed");
    let forced = Plan {
        root: root.clone(),
        candidates: vec![Candidate {
            path: context.preview_dir().join("pdxnext-rust-preview-20260101-010101.exe"),
            is_dir: false,
        }],
    };
    assert!(policy::assert_deletable(&forced, forced.candidates.first().unwrap()).is_err());
    assert!(outside.join("pdxnext-rust-preview-20260101-010101.exe").is_file());
    assert!(outside.join("precious.bin").is_file());
    assert!(std::fs::symlink_metadata(&context.preview_dir()).is_ok(), "the link itself is left in place");
}

#[test]
fn empty_and_missing_roots_are_no_ops() {
    let root = temp_repo("empty");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let calls = std::cell::Cell::new(0);
    let mut probe = probing(&calls, &[]);
    let plan = policy::plan(&context, &State::default(), &probe()).unwrap();
    assert!(plan.candidates.is_empty());
    let report = policy::execute(&context, &plan, true, &mut probe).unwrap();
    assert!(report.planned.is_empty());
    assert!(report.removed.is_empty());
    assert!(report.failures.is_empty());
    assert!(!context.preview_dir().exists(), "planning must not create artifact dirs");
}

#[test]
fn dry_run_and_apply_remove_the_same_stale_preview_candidates() {
    let root = temp_repo("dry-run-equals-apply");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    for stamp in ["20260101-010101", "20260102-010101", "20260103-010101", "20260104-010101", "20260105-010101"] {
        write(&previews.join(preview_name(stamp, None)), stamp.as_bytes());
    }
    let state = State {
        current: Some(preview_name("20260105-010101", None)),
        previous: Some(preview_name("20260104-010101", None)),
        pending: Some(preview_name("20260103-010101", None)),
        history: vec![],
    };
    let dry_calls = std::cell::Cell::new(0);
    let mut dry_probe = probing(&dry_calls, &[]);
    let dry_plan = policy::plan(&context, &state, &dry_probe()).expect("dry plan");
    let dry = policy::execute(&context, &dry_plan, false, &mut dry_probe).expect("dry run");
    let apply_calls = std::cell::Cell::new(0);
    let mut apply_probe = probing(&apply_calls, &[]);
    let apply_plan = policy::plan(&context, &state, &apply_probe()).expect("apply plan");
    let apply = policy::execute(&context, &apply_plan, true, &mut apply_probe).expect("apply");

    assert_eq!(dry_plan.candidates.len(), 2);
    assert_eq!(apply_plan.candidates.len(), 2);
    let dry_set: BTreeSet<_> = dry_plan.candidates.iter().map(|c| c.path.clone()).collect();
    let apply_set: BTreeSet<_> = apply_plan.candidates.iter().map(|c| c.path.clone()).collect();
    assert_eq!(dry_set, apply_set, "planning must produce identical candidates for preview and apply");
    assert_eq!(dry.planned, apply.planned, "dry-run listing must equal applied path list");
    assert!(dry.removed.is_empty(), "dry run never removes");
    assert_eq!(apply.removed.len(), 2);
    assert_eq!(apply.skipped.len(), 0);
    assert_eq!(apply.failures.len(), 0);
    for stamp in ["20260101-010101", "20260102-010101"] {
        assert!(!previews.join(preview_name(stamp, None)).exists());
    }
    for stamp in ["20260103-010101", "20260104-010101", "20260105-010101"] {
        assert!(previews.join(preview_name(stamp, None)).is_file());
    }
}

#[test]
fn same_second_collision_order_uses_the_counter_not_name_sort() {
    let root = temp_repo("collision-order");
    let _guard = RemoveOnDrop(root.clone());
    let context = context(&root);
    let previews = context.preview_dir();
    let stamp = "20260105-010101";
    let base = preview_name(stamp, None);
    let collision = preview_name(stamp, Some(1));
    let newer1 = preview_name(stamp, Some(2));
    let newer2 = preview_name(stamp, Some(3));
    for name in [&base, &collision, &newer1, &newer2] {
        write(&previews.join(name), b"preview");
    }
    let plan = policy::plan(&context, &State::default(), &running(&[])).unwrap();
    let names = planned(&policy::execute(&context, &plan, false, || running(&[])).unwrap());
    assert!(names.contains(&base), "base is older than its collision suffixes");
    assert!(names.contains(&collision), "a -1 collision is stale once -2 and -3 exist");
    assert!(!names.contains(&newer1), "-2 must be one of the newest two");
    assert!(!names.contains(&newer2), "-3 is the newest and must survive");
    assert_eq!(names.len(), 2, "only the base and -1 are stale");
    for name in [&base, &collision, &newer1, &newer2] {
        assert!(previews.join(name).is_file(), "dry run must not delete {name}");
    }
}
