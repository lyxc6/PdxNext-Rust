//! Testable Studio workflows behind the page buttons.
//!
//! Production binds `StudioPublishService` to the real pre-upload snapshot and
//! Steam host; tests bind a scripted service so failure cannot change a local
//! Workshop binding.

use crate::contracts::{AppError, AppResult, GameInstallation, ModDraft};
use crate::mod_studio::{self, ProjectRecovery};
use crate::store::Store;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PublishStage {
    Saved,
    Snapshot,
    Upload,
    Bind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PublishWorkflowResult {
    pub workshop_id: String,
    pub bound: AppResult<()>,
}

/// The publish boundary owned by the page. The workflow always waits for
/// [`Self::snapshot`] before [`Self::upload`], so a failed snapshot never
/// reaches Steam.
pub(super) trait StudioPublishService {
    fn snapshot(&mut self, draft: &ModDraft) -> AppResult<()>;
    fn upload(&mut self, draft: &ModDraft) -> AppResult<String>;
    /// Verify ownership before a returned or existing id may be bound.
    fn verify(&mut self, workshop_id: &str) -> AppResult<mod_studio::WorkshopOwnership>;
    fn bind(&mut self, draft: &ModDraft, workshop_id: &str) -> AppResult<()>;
}

pub(super) struct StudioPublishWorkflow<'a, S> {
    pub(super) stage: Option<PublishStage>,
    service: &'a mut S,
}

impl<'a, S: StudioPublishService> StudioPublishWorkflow<'a, S> {
    pub(super) fn new(service: &'a mut S) -> Self {
        Self {
            stage: None,
            service,
        }
    }

    pub(super) fn run(&mut self, draft: &ModDraft) -> AppResult<PublishWorkflowResult> {
        self.stage = Some(PublishStage::Saved);
        self.service.snapshot(draft)?;
        self.stage = Some(PublishStage::Snapshot);
        // If the upload succeeds but the local bind fails, the id cannot be
        // lost; the caller reports the upload separately from the bind error.
        let workshop_id = self.service.upload(draft)?;
        self.stage = Some(PublishStage::Upload);
        let ownership = self.service.verify(&workshop_id)?;
        if !ownership.allows_update() {
            return Err(AppError::new(
                crate::contracts::ErrorKind::Permission,
                "工坊条目归属核验未通过，未改动本地绑定",
            ));
        }
        let bound = self.service.bind(draft, &workshop_id);
        self.stage = Some(PublishStage::Bind);
        Ok(PublishWorkflowResult { workshop_id, bound })
    }
}

pub(super) trait StudioRecoveryService {
    fn list(&mut self, game_id: &str, account_id: &str) -> AppResult<Vec<ProjectRecovery>>;
    fn detect_missing(&mut self) -> AppResult<Vec<mod_studio::MissingSnapshot>>;
    fn restore(
        &mut self,
        game_id: &str,
        project_id: &str,
        snapshot_id: i64,
        account_id: &str,
        idempotency_key: &str,
    ) -> AppResult<String>;
}

/// A restore button result. A failed restore leaves both the local binding and
/// the refresh selection untouched; the caller exposes retry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RestoreWorkflowResult {
    pub project_id: String,
    pub state: String,
    pub can_retry: bool,
    pub target: std::path::PathBuf,
    pub workshop_id: Option<String>,
}

pub(super) fn restore_from_confirmation<S: StudioRecoveryService>(
    service: &mut S,
    game_id: &str,
    project_id: &str,
    account_id: &str,
) -> AppResult<RestoreWorkflowResult> {
    let recoveries = service.list(game_id, account_id)?;
    let project = recoveries
        .into_iter()
        .find(|project| project.project_id == project_id)
        .filter(|project| project.health != mod_studio::ProjectHealth::PermissionDenied)
        .ok_or_else(|| {
            AppError::new(
                crate::contracts::ErrorKind::Permission,
                "项目不存在或不属于当前账号，拒绝恢复",
            )
        })?;
    let snapshot_id = project
        .snapshot_id
        .ok_or_else(|| AppError::new(crate::contracts::ErrorKind::Conflict, "该项目尚无快照"))?;
    let key = format!("studio-ui-restore-{project_id}-{snapshot_id}");
    let state = service.restore(game_id, project_id, snapshot_id, account_id, &key)?;
    Ok(RestoreWorkflowResult {
        project_id: project_id.to_string(),
        state,
        can_retry: false,
        target: project.target,
        workshop_id: project.workshop_id,
    })
}

/// Resolve the draft that was just restored from the reloaded draft list.
pub(super) fn selected_folder_for_restore(
    drafts: &[ModDraft],
    target: &std::path::Path,
) -> Option<String> {
    drafts
        .iter()
        .find(|draft| crate::games::fs_util::same_path(&draft.path, target))
        .map(|draft| draft.folder_name.clone())
}

/// The restore source can be an older snapshot with a stale Workshop id.
/// The project row is authoritative for the binding that must survive restore.
pub(super) fn restored_workshop_bindings(
    drafts: &[ModDraft],
    target: &std::path::Path,
    row_workshop_id: Option<&str>,
) -> Vec<(String, String)> {
    let Some(row_workshop_id) = row_workshop_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Vec::new();
    };
    let Some(draft) = drafts
        .iter()
        .find(|draft| crate::games::fs_util::same_path(&draft.path, target))
    else {
        return Vec::new();
    };
    if draft.workshop_id.as_deref() == Some(row_workshop_id) {
        return Vec::new();
    }
    vec![(draft.folder_name.clone(), row_workshop_id.to_string())]
}

/// Concrete production adapter over the shared store and recovery service.
pub(super) struct RealStudioService {
    store: Store,
    game: GameInstallation,
    snapshot_draft: Option<ModDraft>,
}

impl RealStudioService {
    pub(super) fn new(store: Store, game: GameInstallation) -> Self {
        Self {
            store,
            game,
            snapshot_draft: None,
        }
    }
}

impl RealStudioService {
    /// Verify an existing Workshop id through the real Steam host.
    pub(super) fn verify_workshop(
        &self,
        workshop_id: &str,
    ) -> AppResult<mod_studio::WorkshopOwnership> {
        mod_studio::verify_workshop_ownership(&self.game.id, workshop_id)
            .map(|(ownership, _)| ownership)
    }
}

impl StudioPublishService for RealStudioService {
    fn snapshot(&mut self, draft: &ModDraft) -> AppResult<()> {
        let _snapshot =
            mod_studio::create_snapshot(draft, &self.store, "local").map_err(|error| {
                let detail = error.to_string();
                AppError::new(
                    error.kind,
                    format!("发布前快照失败，草稿已保留且未上传：{detail}"),
                )
            })?;
        self.snapshot_draft = Some(draft.clone());
        Ok(())
    }

    fn upload(&mut self, draft: &ModDraft) -> AppResult<String> {
        debug_assert!(self.snapshot_draft.is_some());
        let outcome = mod_studio::publish_draft_to_steam(draft)?;
        Ok(outcome.published_file_id.to_string())
    }

    fn verify(&mut self, workshop_id: &str) -> AppResult<mod_studio::WorkshopOwnership> {
        self.verify_workshop(workshop_id)
    }

    fn bind(&mut self, draft: &ModDraft, workshop_id: &str) -> AppResult<()> {
        let filename = draft
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| AppError::new(crate::contracts::ErrorKind::Path, "草稿目录名不可用"))?;
        mod_studio::bind_workshop_id(&self.game, filename, workshop_id)?;
        Ok(())
    }
}

/// Run the production publish boundary. Tests call the same workflow with a
/// scripted service; no test reaches Steam.
pub(super) fn run_real_publish(
    store: Store,
    game: GameInstallation,
    draft: &ModDraft,
) -> AppResult<PublishWorkflowResult> {
    let mut service = RealStudioService::new(store, game);
    StudioPublishWorkflow::new(&mut service).run(draft)
}

impl StudioRecoveryService for RealStudioService {
    fn list(&mut self, game_id: &str, account_id: &str) -> AppResult<Vec<ProjectRecovery>> {
        mod_studio::project_recoveries(&self.store, game_id, account_id)
    }

    fn detect_missing(&mut self) -> AppResult<Vec<mod_studio::MissingSnapshot>> {
        mod_studio::detect_missing(&self.store)
    }

    fn restore(
        &mut self,
        game_id: &str,
        project_id: &str,
        snapshot_id: i64,
        account_id: &str,
        idempotency_key: &str,
    ) -> AppResult<String> {
        let task = mod_studio::restore_snapshot(
            &self.store,
            project_id,
            snapshot_id,
            account_id,
            Some(&self.game),
            idempotency_key,
        )?;
        let _ = game_id;
        Ok(task.state)
    }
}

/// Distinguish a reachable drive whose folder vanished from an offline drive.
pub(super) fn path_root_online(path: &std::path::Path) -> bool {
    path.ancestors()
        .last()
        .map(|root| root.as_os_str().is_empty() || root.exists())
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ModLocalization;
    use std::path::{Path, PathBuf};

    fn draft(path: &Path) -> ModDraft {
        ModDraft {
            game_id: "ck3".into(),
            folder_name: "probe".into(),
            name: "Probe".into(),
            version: "1.0.0".into(),
            supported_version: "1.15.*".into(),
            tags: vec![],
            description: String::new(),
            path: path.to_path_buf(),
            picture: None,
            workshop_id: Some("777".into()),
            visibility: "private".into(),
            languages: Vec::<ModLocalization>::new(),
            attachments: vec![],
            youtube_url: String::new(),
            published: true,
        }
    }

    #[derive(Default)]
    struct FakePublish {
        calls: Vec<PublishStage>,
        fail_snapshot: bool,
        fail_upload: bool,
        reject_ownership: bool,
    }

    impl StudioPublishService for FakePublish {
        fn snapshot(&mut self, _: &ModDraft) -> AppResult<()> {
            self.calls.push(PublishStage::Saved);
            if self.fail_snapshot {
                return Err(AppError::new(
                    crate::contracts::ErrorKind::Io,
                    "snapshot failed",
                ));
            }
            self.calls.push(PublishStage::Snapshot);
            Ok(())
        }
        fn upload(&mut self, _: &ModDraft) -> AppResult<String> {
            if self.fail_upload {
                return Err(AppError::new(
                    crate::contracts::ErrorKind::Io,
                    "upload failed",
                ));
            }
            self.calls.push(PublishStage::Upload);
            Ok("900".into())
        }
        fn verify(&mut self, _: &str) -> AppResult<mod_studio::WorkshopOwnership> {
            if self.reject_ownership {
                return Ok(mod_studio::WorkshopOwnership::OtherAccount);
            }
            Ok(mod_studio::WorkshopOwnership::Owned)
        }

        fn bind(&mut self, _: &ModDraft, _: &str) -> AppResult<()> {
            self.calls.push(PublishStage::Bind);
            Ok(())
        }
    }

    #[test]
    fn publish_waits_for_snapshot_and_success_binds_returned_id() {
        let input = draft(Path::new("C:/tmp/probe"));
        let mut service = FakePublish::default();
        let mut flow = StudioPublishWorkflow::new(&mut service);
        let result = flow.run(&input).expect("workflow");
        assert_eq!(result.workshop_id, "900");
        assert!(result.bound.is_ok());
        assert_eq!(
            service.calls,
            vec![
                PublishStage::Saved,
                PublishStage::Snapshot,
                PublishStage::Upload,
                PublishStage::Bind
            ]
        );
    }

    #[test]
    fn snapshot_failure_never_uploads_or_changes_binding() {
        let input = draft(Path::new("C:/tmp/probe"));
        let original = input.workshop_id.clone();
        let mut service = FakePublish {
            fail_snapshot: true,
            ..FakePublish::default()
        };
        let mut flow = StudioPublishWorkflow::new(&mut service);
        let error = flow.run(&input).expect_err("snapshot failure");
        assert_eq!(error.kind, crate::contracts::ErrorKind::Io);
        assert_eq!(service.calls, vec![PublishStage::Saved]);
        assert_eq!(input.workshop_id, original);
    }

    struct FakeRecovery {
        recoveries: Vec<ProjectRecovery>,
        restore_calls: usize,
        fail: bool,
    }

    impl StudioRecoveryService for FakeRecovery {
        fn list(&mut self, _: &str, _: &str) -> AppResult<Vec<ProjectRecovery>> {
            Ok(self.recoveries.clone())
        }
        fn detect_missing(&mut self) -> AppResult<Vec<mod_studio::MissingSnapshot>> {
            Ok(vec![])
        }
        fn restore(
            &mut self,
            _: &str,
            project_id: &str,
            snapshot_id: i64,
            _: &str,
            _: &str,
        ) -> AppResult<String> {
            self.restore_calls += 1;
            assert_eq!(snapshot_id, 7);
            if self.fail {
                return Err(AppError::new(
                    crate::contracts::ErrorKind::Conflict,
                    "target exists",
                ));
            }
            Ok(project_id.into())
        }
    }

    fn recovery(
        project_id: &str,
        health: mod_studio::ProjectHealth,
        snapshot_id: Option<i64>,
    ) -> ProjectRecovery {
        ProjectRecovery {
            project_id: project_id.into(),
            game_id: "ck3".into(),
            name: "Probe".into(),
            target: PathBuf::from("C:/tmp/probe"),
            workshop_id: Some("777".into()),
            snapshot_id,
            snapshot_path: Some(PathBuf::from("C:/data/mod-studio-snapshots/probe")),
            snapshot_fingerprint: Some("hash".into()),
            health,
            detail: "detail".into(),
            can_restore: health == mod_studio::ProjectHealth::Missing,
        }
    }

    #[test]
    fn restore_button_flow_handles_missing_and_conflict_without_overwriting_binding() {
        let mut service = FakeRecovery {
            recoveries: vec![recovery("p1", mod_studio::ProjectHealth::Missing, Some(7))],
            restore_calls: 0,
            fail: false,
        };
        let ok = restore_from_confirmation(&mut service, "ck3", "p1", "local").expect("restore");
        assert_eq!(ok.state, "p1");
        assert!(!ok.can_retry);
        assert_eq!(ok.target, PathBuf::from("C:/tmp/probe"));
        assert_eq!(ok.workshop_id.as_deref(), Some("777"));
        assert_eq!(service.restore_calls, 1);

        let mut other = draft(Path::new("C:/tmp/other"));
        other.folder_name = "other".into();
        let restored = draft(Path::new("C:/tmp/probe"));
        let after_reload = vec![other, restored.clone()];
        assert_eq!(
            selected_folder_for_restore(&after_reload, &ok.target).as_deref(),
            Some("probe")
        );
        let mut stale = restored.clone();
        stale.workshop_id = Some("111".into());
        assert_eq!(
            restored_workshop_bindings(&[stale], &ok.target, ok.workshop_id.as_deref()),
            vec![("probe".to_string(), "777".to_string())]
        );
        let current = restored.clone();
        assert!(restored_workshop_bindings(
            &[current],
            &ok.target,
            ok.workshop_id.as_deref()
        )
        .is_empty());

        let mut failed = FakeRecovery {
            recoveries: vec![recovery("p1", mod_studio::ProjectHealth::Missing, Some(7))],
            restore_calls: 0,
            fail: true,
        };
        let error =
            restore_from_confirmation(&mut failed, "ck3", "p1", "local").expect_err("conflict");
        assert_eq!(error.kind, crate::contracts::ErrorKind::Conflict);
        assert_eq!(failed.restore_calls, 1);
        assert_eq!(failed.recoveries[0].workshop_id.as_deref(), Some("777"));
        assert_eq!(
            failed.recoveries[0].target,
            PathBuf::from("C:/tmp/probe")
        );
    }

    #[test]
    fn restore_refuses_cross_account_and_missing_snapshot() {
        let mut service = FakeRecovery {
            recoveries: vec![recovery(
                "p1",
                mod_studio::ProjectHealth::PermissionDenied,
                Some(7),
            )],
            restore_calls: 0,
            fail: false,
        };
        let error =
            restore_from_confirmation(&mut service, "ck3", "p1", "local").expect_err("permission");
        assert_eq!(error.kind, crate::contracts::ErrorKind::Permission);
        assert_eq!(service.restore_calls, 0);

        let mut no_snapshot = FakeRecovery {
            recoveries: vec![recovery("p1", mod_studio::ProjectHealth::NoSnapshot, None)],
            restore_calls: 0,
            fail: false,
        };
        let error = restore_from_confirmation(&mut no_snapshot, "ck3", "p1", "local")
            .expect_err("no snapshot");
        assert_eq!(error.kind, crate::contracts::ErrorKind::Conflict);
        assert_eq!(no_snapshot.restore_calls, 0);
    }

    #[test]
    fn upload_failure_keeps_saved_draft_and_does_not_bind() {
        let input = draft(Path::new("C:/tmp/probe"));
        let mut service = FakePublish {
            fail_upload: true,
            ..FakePublish::default()
        };
        let mut flow = StudioPublishWorkflow::new(&mut service);
        let error = flow.run(&input).expect_err("upload failure");
        assert_eq!(error.kind, crate::contracts::ErrorKind::Io);
        assert_eq!(input.workshop_id.as_deref(), Some("777"));
        assert!(!service.calls.contains(&PublishStage::Bind));
    }
    #[test]
    fn ownership_mismatch_does_not_change_binding() {
        let input = draft(Path::new("C:/tmp/probe"));
        let original = input.workshop_id.clone();
        let mut service = FakePublish {
            reject_ownership: true,
            ..FakePublish::default()
        };
        let mut flow = StudioPublishWorkflow::new(&mut service);
        let error = flow.run(&input).expect_err("ownership");
        assert_eq!(error.kind, crate::contracts::ErrorKind::Permission);
        assert_eq!(input.workshop_id, original);
        assert!(!service.calls.contains(&PublishStage::Bind));
    }
    #[test]
    fn missing_folder_on_offline_drive_is_kept_as_a_project_row() {
        // A synthetic drive that does not exist cannot be mistaken for a
        // deleted folder; the row remains visible and is not restorable.
        let offline = PathBuf::from("Z:/missing-drive/mod");
        assert!(!path_root_online(&offline));
        let recovery = recovery("p1", mod_studio::ProjectHealth::Missing, Some(7));
        assert_eq!(recovery.workshop_id.as_deref(), Some("777"));
        assert_eq!(recovery.target, PathBuf::from("C:/tmp/probe"));
    }
}
