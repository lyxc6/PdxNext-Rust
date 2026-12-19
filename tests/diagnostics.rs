use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pdxnext_rust::diagnostics::*;
use pdxnext_rust::diagnostics::perf::{FrameHistory, SampleInterval};
use pdxnext_rust::diagnostics::runtime::{clear_cache, CLEARABLE_CACHES};
use pdxnext_rust::diagnostics::summary::{image_cache_usage, DiagnosticsSummary};
use pdxnext_rust::diagnostics::viewer::{read_view_tail, LogFilter};
use pdxnext_rust::settings::AppSettings;
use pdxnext_rust::store::{ImageRecord, Store};

fn temp_dir(name: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "pdxnext-diagnostics-{name}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn redacts_explicit_secrets_url_credentials_and_mcp_keys() {
    let settings = AppSettings {
        translation_api_key: "secret-api-key-987".to_string(),
        proxy_url: "http://alice:topsecret@127.0.0.1:7890".to_string(),
        mcp_access_key_sha256: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()),
        ..AppSettings::default()
    };
    let secrets = log_secrets(&settings);
    let text = "api=secret-api-key-987 proxy=http://alice:topsecret@127.0.0.1:7890 key=pdxmcp_ABCdef_123 auth=Bearer tok123 hash=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let redacted = redact_text(text, &secrets);
    assert!(!redacted.contains("secret-api-key-987"));
    assert!(!redacted.contains("topsecret"));
    assert!(!redacted.contains("pdxmcp_ABCdef_123"));
    assert!(!redacted.contains("tok123"));
    assert!(!redacted.contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    assert!(redacted.contains("http://***@127.0.0.1:7890"));
    assert!(redacted.contains("Bearer ***"));
    assert!(redacted.contains("pdxmcp_***"));

    let json = redacted_settings_json(&settings);
    assert!(!json.contains("secret-api-key-987"));
    assert!(!json.contains("topsecret"));
    assert!(!json.contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    assert!(json.contains("***"));
}

#[test]
fn log_tail_is_bounded_and_drops_partial_first_line() {
    let dir = temp_dir("tail");
    let path = dir.join("game.log");
    let content = format!("{}\nlast line ok\n", "x".repeat(500));
    fs::write(&path, content).unwrap();
    let (tail, truncated) = read_log_tail(&path, 40).unwrap();
    assert!(truncated);
    assert!(tail.contains("last line ok"));
    assert!(!tail.contains("xxxx"));
    assert!(tail.len() <= 40);
    let (all, not_truncated) = read_log_tail(&path, 4096).unwrap();
    assert!(!not_truncated);
    assert!(all.contains("last line ok"));
    assert!(read_log_tail(&dir.join("missing.log"), 64).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn log_summary_counts_errors_warnings_and_keeps_last_error() {
    let text =
        "INFO starting\nWARN missing texture\nERROR first failure\ninfo ok\nError second failure\n";
    let summary = summarize_log(text);
    assert_eq!(summary.lines, 5);
    assert_eq!(summary.errors, 2);
    assert_eq!(summary.warnings, 1);
    assert_eq!(summary.last_error.as_deref(), Some("Error second failure"));
}

#[test]
fn discovery_finds_game_and_app_logs_with_redaction() {
    let dir = temp_dir("discovery");
    let game = dir.join("game");
    let app = dir.join("app");
    fs::create_dir_all(game.join("logs")).unwrap();
    fs::create_dir_all(app.join("logs")).unwrap();
    fs::write(
        game.join("logs").join("error.log"),
        "ERROR game failure; key=pdxmcp_secret123 Bearer abcdef\n",
    )
    .unwrap();
    fs::write(
        app.join("logs").join("app.log"),
        "INFO app started proxy http://user:pass@localhost:8080\n",
    )
    .unwrap();
    let settings = AppSettings::default();
    let logs = discover_logs(&[game.clone()], &app, &settings);
    assert_eq!(logs.len(), 2);
    for log in &logs {
        assert!(!log.preview.contains("pdxmcp_secret123"));
        assert!(!log.preview.contains("abcdef"));
        assert!(!log.preview.contains("user:pass"));
        assert!(!log.preview.contains("pass@"));
    }
    assert!(logs.iter().any(|log| log.source == "game"));
    assert!(logs.iter().any(|log| log.source == "application"));
    assert!(
        logs.iter()
            .find(|log| log.source == "game")
            .unwrap()
            .summary
            .errors
            >= 1
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cache_sizes_counts_nested_files_only_for_present_directories() {
    let dir = temp_dir("cache");
    fs::create_dir_all(dir.join("cache").join("nested")).unwrap();
    fs::write(dir.join("cache").join("a.bin"), vec![1u8; 10]).unwrap();
    fs::write(
        dir.join("cache").join("nested").join("b.bin"),
        vec![2u8; 20],
    )
    .unwrap();
    let sizes = cache_sizes(&dir);
    let cache = sizes.iter().find(|entry| entry.name == "cache").unwrap();
    assert!(cache.exists);
    assert_eq!(cache.size_bytes, 30);
    assert_eq!(cache.file_count, 2);
    let thumbnails = sizes
        .iter()
        .find(|entry| entry.name == "thumbnails")
        .unwrap();
    assert!(!thumbnails.exists);
    assert_eq!(thumbnails.size_bytes, 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn network_warnings_cover_empty_proxy_and_missing_translation_base() {
    let settings = AppSettings {
        proxy_mode: "manual".to_string(),
        proxy_url: "".to_string(),
        translation_engine: "openai".to_string(),
        translation_api_base: "".to_string(),
        ..AppSettings::default()
    };
    let warnings = network_warnings(&settings);
    assert!(warnings.iter().any(|entry| entry.id == "proxy-empty"));
    assert!(warnings.iter().any(|entry| entry.id == "translation-base"));

    let healthy = AppSettings {
        proxy_mode: "direct".to_string(),
        translation_engine: "off".to_string(),
        ..AppSettings::default()
    };
    assert!(network_warnings(&healthy).is_empty());
}

#[test]
fn startup_marker_and_report_export_are_redacted() {
    let dir = temp_dir("report");
    write_startup_marker(&dir).unwrap();
    assert!(startup_elapsed_ms(&dir).is_some());
    assert!(startup_marker_path(&dir).is_file());
    let settings = AppSettings {
        translation_api_key: "do-not-export-me".to_string(),
        proxy_mode: "manual".to_string(),
        proxy_url: "http://user:pass@127.0.0.1:8080".to_string(),
        ..AppSettings::default()
    };
    let path = export_report(&settings, &dir, &[], 2, Some(123)).unwrap();
    let report_text = fs::read_to_string(path).unwrap();
    assert!(report_text.contains("\"game_count\": 2"));
    assert!(report_text.contains("\"startup_ms\": 123"));
    assert!(!report_text.contains("do-not-export-me"));
    assert!(!report_text.contains("user:pass"));
    assert!(report_text.contains("\"settings_redacted_json\""));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn view_tail_is_skipped_until_the_file_changes() {
    let dir = temp_dir("view-stamp");
    let path = dir.join("app.log");
    fs::write(&path, "INFO first\n").unwrap();
    let first = read_view_tail(&path, &[], None).unwrap().unwrap();
    assert_eq!(first.lines.len(), 1);
    assert_eq!(first.lines[0].text, "INFO first");
    assert_eq!(first.errors, 0);
    assert_eq!(first.warnings, 0);
    assert_eq!(first.other, 1);
    assert!(!first.truncated);

    // An unchanged file costs no read at all.
    assert!(read_view_tail(&path, &[], Some(first.stamp)).unwrap().is_none());

    fs::write(&path, "INFO first\nERROR boom\n").unwrap();
    let second = read_view_tail(&path, &[], Some(first.stamp)).unwrap().unwrap();
    assert_eq!(second.lines.len(), 2);
    assert_eq!(second.errors, 1);
    assert!(read_view_tail(&path, &[], Some(second.stamp)).unwrap().is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn view_tail_redacts_secrets_and_bounds_single_lines() {
    let dir = temp_dir("view-redact");
    let path = dir.join("app.log");
    let long = "x".repeat(5000);
    fs::write(
        &path,
        format!(
            "INFO token=pdxmcp_abcdef_123\nWARN careful\nERROR boom {long}\n"
        ),
    )
    .unwrap();
    let tail = read_view_tail(&path, &[], None).unwrap().unwrap();
    assert_eq!(tail.errors, 1);
    assert_eq!(tail.warnings, 1);
    assert_eq!(tail.other, 1);
    assert!(tail.lines.iter().all(|line| !line.text.contains("pdxmcp_abcdef_123")));
    assert!(tail.lines.iter().all(|line| !line.text.contains("abcdef_123")));
    let longest = tail
        .lines
        .iter()
        .map(|line| line.text.chars().count())
        .max()
        .unwrap();
    assert!(longest <= 2049, "line was not bounded: {longest}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn log_filter_selects_a_single_level() {
    let dir = temp_dir("view-filter");
    let path = dir.join("app.log");
    fs::write(&path, "INFO ok\nWARN careful\nERROR boom\n").unwrap();
    let tail = read_view_tail(&path, &[], None).unwrap().unwrap();
    assert!(LogFilter::All.matches(LogFilter::Error));
    assert!(LogFilter::Error.matches(LogFilter::Error));
    assert!(!LogFilter::Error.matches(LogFilter::Warning));
    assert!(!LogFilter::Warning.matches(LogFilter::Other));
    assert_eq!(tail.matching(LogFilter::Error).count(), 1);
    assert_eq!(tail.matching(LogFilter::Warning).count(), 1);
    assert_eq!(tail.matching(LogFilter::All).count(), 3);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clear_cache_only_touches_whitelisted_directories() {
    let dir = temp_dir("clear-cache");
    fs::create_dir_all(dir.join("cache").join("nested")).unwrap();
    fs::write(dir.join("cache").join("nested").join("a.bin"), vec![1u8; 8]).unwrap();
    fs::create_dir_all(dir.join("logs")).unwrap();
    fs::write(dir.join("logs").join("keep.log"), b"keep").unwrap();

    // Logs are not rebuildable, so they are rejected even when they exist.
    assert!(clear_cache(&dir, "logs").is_err());
    assert!(clear_cache(&dir, "not-a-cache").is_err());
    assert!(dir.join("logs").join("keep.log").is_file());

    assert!(clear_cache(&dir, "cache").is_ok());
    assert!(!dir.join("cache").exists());
    // Clearing a cache that is already gone succeeds.
    assert!(clear_cache(&dir, "cache").is_ok());
    assert!(CLEARABLE_CACHES.contains(&"cache"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn exported_report_omits_local_paths_and_proxy_details() {
    let dir = temp_dir("shareable");
    fs::create_dir_all(dir.join("logs")).unwrap();
    fs::write(dir.join("logs").join("app.log"), "ERROR boom\n").unwrap();
    let settings = AppSettings {
        translation_api_key: "secret-api-key-987".to_string(),
        proxy_mode: "manual".to_string(),
        proxy_url: "http://alice:topsecret@127.0.0.1:7890".to_string(),
        mcp_access_key_sha256: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()),
        ..AppSettings::default()
    };
    let path = export_report(&settings, &dir, &[], 3, Some(42)).unwrap();
    let report_text = fs::read_to_string(path).unwrap();
    assert!(
        !report_text.contains("pdxnext-diagnostics-shareable"),
        "data root leaked into report"
    );
    assert!(!report_text.contains("secret-api-key-987"));
    assert!(!report_text.contains("topsecret"));
    assert!(!report_text.contains("alice"));
    assert!(!report_text.contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    assert!(report_text.contains("<app-data>"));
    assert!(report_text.contains("app.log"));
    assert!(report_text.contains("\"game_count\": 3"));
    assert!(report_text.contains("\"startup_ms\": 42"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diagnostics_summary_round_trips_through_the_store() {
    let dir = temp_dir("summary-store");
    let store = Store::open(&dir).expect("open store");
    let summary = DiagnosticsSummary {
        scanned_at_ms: 11,
        app_version: "0.1.0".to_string(),
        startup_ms: Some(42),
        game_count: 1,
        log_count: 2,
        log_lines: 10,
        log_errors: 1,
        log_warnings: 2,
        cache_bytes: 4096,
        cache_files: 3,
        warning_count: 1,
        image_cache_entries: 0,
        image_cache_bytes: 0,
    };
    summary.save(&store).expect("save summary");
    assert_eq!(
        DiagnosticsSummary::load(&store).expect("load summary"),
        Some(summary)
    );
    drop(store);
    // The writer thread may still be releasing the database file.
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn image_cache_usage_sums_the_unified_index() {
    let dir = temp_dir("image-usage");
    let store = Store::open(&dir).expect("open store");
    store
        .repos()
        .images
        .upsert(&ImageRecord {
            key: "cover-a".to_string(),
            source: "test".to_string(),
            url: None,
            relative_path: "images/a.png".to_string(),
            content_hash: Some("hash".to_string()),
            width: Some(32),
            height: Some(32),
            bytes: Some(2048),
            validated_at: None,
            accessed_at: 1,
            last_used_at: None,
        })
        .expect("index an image");
    let usage = image_cache_usage(&store).expect("read usage");
    assert_eq!(usage.entries, 1);
    assert_eq!(usage.bytes, 2048);
    drop(store);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn frame_history_reports_idle_without_drawn_frames() {
    let history = FrameHistory::new(16);
    let summary = history.summary(Instant::now(), Duration::from_secs(1));
    assert!(summary.activity.is_idle());
    assert!(summary.fps.is_none());
}

#[test]
fn frame_history_reports_fps_and_percentiles_for_steady_frames() {
    let now = Instant::now();
    let mut history = FrameHistory::new(64);
    for index in 0..40u32 {
        history.record(now - Duration::from_millis(16 * (39 - index) as u64));
    }
    let summary = history.summary(now, Duration::from_secs(1));
    assert!(!summary.activity.is_idle());
    assert!(summary.fps.unwrap_or_default() > 0.0);
    assert!((summary.p95_ms.unwrap_or_default() - 16.0).abs() < 0.5);
    assert_eq!(summary.jank, 0);
}

#[test]
fn sample_interval_indices_round_trip() {
    for interval in SampleInterval::ALL {
        assert_eq!(SampleInterval::from_index(interval.index()), interval);
    }
}
