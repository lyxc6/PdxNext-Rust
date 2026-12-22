//! Pure local filesystem sampling for Steam Workshop download progress.
//!
//! Used by the default `short_lived` Workshop host mode so progress can be
//! observed without initializing Steamworks or making Steam report the game
//! as running.

use super::metadata::parse_appworkshop;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_WALK_DEPTH: usize = 10;
const MAX_WALK_ENTRIES: usize = 4_096;

/// Snapshot of a Workshop item's local download state across Steam libraries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalDownloadSample {
    /// Content directory is present and `appworkshop_<app_id>.acf` lists it
    /// under `WorkshopItemsInstalled` with no active staging directory.
    Installed { size_bytes: u64 },
    /// Staging files exist under `steamapps/workshop/downloads/<app_id>/<item_id>`.
    Downloading {
        bytes_downloaded: u64,
        bytes_total: u64,
    },
    /// Item is not yet installed and has no local staging files yet.
    Pending { bytes_total: u64 },
}

/// Inspect Steam libraries for a single Workshop item without starting Steamworks.
pub fn sample_local_download(
    libraries: &[PathBuf],
    app_id: u32,
    item_id: u64,
    expected_total: Option<u64>,
) -> LocalDownloadSample {
    let item_key = item_id.to_string();
    let app_key = app_id.to_string();
    let fallback_total = expected_total.unwrap_or(0);

    let mut acf_installed_size: Option<u64> = None;
    for library in libraries {
        let acf_path = library
            .join("steamapps")
            .join("workshop")
            .join(format!("appworkshop_{app_id}.acf"));
        let Ok(text) = fs::read_to_string(&acf_path) else {
            continue;
        };
        let state = parse_appworkshop(&text);
        if let Some(info) = state.installed.get(&item_key) {
            acf_installed_size = Some(info.size);
            break;
        }
    }

    let mut staging_bytes: u64 = 0;
    let mut has_staging = false;
    let mut content_exists = false;

    for library in libraries {
        let workshop = library.join("steamapps").join("workshop");
        let content_dir = workshop.join("content").join(&app_key).join(&item_key);
        if content_dir.is_dir() {
            content_exists = true;
        }
        let download_dir = workshop.join("downloads").join(&app_key).join(&item_key);
        if download_dir.is_dir() {
            has_staging = true;
            staging_bytes = staging_bytes.saturating_add(dir_size_bounded(&download_dir));
        }
        let patch_file = workshop
            .join("downloads")
            .join(format!("state_{app_id}_{item_id}.patch"));
        if let Ok(meta) = fs::metadata(&patch_file) {
            if meta.is_file() {
                has_staging = true;
                staging_bytes = staging_bytes.saturating_add(meta.len());
            }
        }
    }

    if content_exists && acf_installed_size.is_some() && !has_staging {
        return LocalDownloadSample::Installed {
            size_bytes: acf_installed_size.unwrap_or(fallback_total),
        };
    }

    if has_staging || staging_bytes > 0 {
        let bytes_total = acf_installed_size
            .filter(|size| *size > 0)
            .unwrap_or(fallback_total);
        return LocalDownloadSample::Downloading {
            bytes_downloaded: staging_bytes,
            bytes_total,
        };
    }

    LocalDownloadSample::Pending {
        bytes_total: acf_installed_size
            .filter(|size| *size > 0)
            .unwrap_or(fallback_total),
    }
}

fn dir_size_bounded(root: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut visited: usize = 0;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_WALK_DEPTH || visited >= MAX_WALK_ENTRIES {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if visited >= MAX_WALK_ENTRIES {
                break;
            }
            visited += 1;
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            } else if file_type.is_dir() && depth + 1 <= MAX_WALK_DEPTH {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_lib(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pdxnext-local-prog-{tag}-{nanos}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn pending_when_nothing_exists_on_disk() {
        let lib = temp_lib("pending");
        let sample = sample_local_download(&[lib.clone()], 394360, 12345, Some(500));
        assert_eq!(sample, LocalDownloadSample::Pending { bytes_total: 500 });
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn reports_downloading_bytes_from_staging_dir_and_patch() {
        let lib = temp_lib("downloading");
        let staging = lib.join("steamapps/workshop/downloads/394360/12345/common");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("a.bin"), vec![0u8; 120]).unwrap();
        fs::write(
            lib.join("steamapps/workshop/downloads/state_394360_12345.patch"),
            vec![0u8; 30],
        )
        .unwrap();

        let sample = sample_local_download(&[lib.clone()], 394360, 12345, Some(1000));
        assert_eq!(
            sample,
            LocalDownloadSample::Downloading {
                bytes_downloaded: 150,
                bytes_total: 1000
            }
        );
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn reports_installed_only_when_content_and_acf_ready_without_staging() {
        let lib = temp_lib("installed");
        let workshop = lib.join("steamapps/workshop");
        let content = workshop.join("content/394360/12345");
        let staging = workshop.join("downloads/394360/12345");
        fs::create_dir_all(&content).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("part"), vec![0u8; 64]).unwrap();
        fs::write(
            workshop.join("appworkshop_394360.acf"),
            r#"
"AppWorkshop"
{
    "WorkshopItemsInstalled"
    {
        "12345"
        {
            "size" "2048"
            "timeupdated" "1700000000"
        }
    }
}
"#,
        )
        .unwrap();

        // While staging still exists, it is still downloading.
        assert_eq!(
            sample_local_download(&[lib.clone()], 394360, 12345, None),
            LocalDownloadSample::Downloading {
                bytes_downloaded: 64,
                bytes_total: 2048
            }
        );

        // Once Steam clears staging, the item is installed.
        fs::remove_dir_all(&staging).unwrap();
        assert_eq!(
            sample_local_download(&[lib.clone()], 394360, 12345, None),
            LocalDownloadSample::Installed { size_bytes: 2048 }
        );
        let _ = fs::remove_dir_all(&lib);
    }
}
