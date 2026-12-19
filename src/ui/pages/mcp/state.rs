//! MCP page state and key-write operations.

use super::prelude::*;

/// Widest readable column for the form.
pub(super) const CONTENT_WIDTH: f32 = 760.0;
/// Label column of a settings row.
pub(super) const LABEL_COLUMN: f32 = 200.0;
/// Below this form width the rows stack.
pub(super) const NARROW_FORM_WIDTH: f32 = 520.0;
/// Number of call records shown in the log.
pub(super) const HISTORY_LIMIT: usize = 100;

/// Config file each client expects the `pdxnext` entry to live in.
pub(super) const CLIENT_PATHS: [&str; 6] = [
    r"%APPDATA%\Claude\claude_desktop_config.json",
    "<项目>\\.mcp.json",
    "~/.codex/config.toml",
    "~/.cursor/mcp.json",
    "<项目>\\.vscode\\mcp.json",
    "~/.zcode/cli/config.json",
];

/// Density-driven measurements shared by every group on the page.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) narrow: bool,
    pub(super) group_height: f32,
}

pub(super) fn layout(view: &AppView, viewport: Size<Pixels>) -> Layout {
    let typography = theme::typography();
    let group_height = match typography.density {
        theme::Density::Compact => 44.0,
        _ => 60.0,
    };
    let sidebar = if viewport.width < px(900.0) { 56.0 } else { 200.0 };
    let padding = match typography.density {
        theme::Density::Compact => 24.0,
        theme::Density::Standard => 28.0,
        theme::Density::Loose => 32.0,
    };
    let available = f32::from(viewport.width) - sidebar - padding * 2.0;
    let form_width = available.max(0.0).min(CONTENT_WIDTH);
    Layout {
        narrow: form_width < NARROW_FORM_WIDTH,
        group_height,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ResultFilter {
    #[default]
    All,
    Success,
    Failure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyAction {
    Rotate,
    Revoke,
}

pub(super) enum KeyWrite {
    SetEnabled { id: String, grant: KeyGrant },
    UpdatePermissions { id: String, grant: KeyGrant },
    Rotate { id: String },
    Revoke { id: String },
    Create { grant: KeyGrant },
}

#[derive(Clone, Copy)]
pub(super) enum KeyWriteAction {
    Enabled,
    Permissions,
    Rotate,
    Revoke,
    Create,
}

impl KeyWrite {
    pub(super) fn action(&self) -> KeyWriteAction {
        match self {
            Self::SetEnabled { .. } => KeyWriteAction::Enabled,
            Self::UpdatePermissions { .. } => KeyWriteAction::Permissions,
            Self::Rotate { .. } => KeyWriteAction::Rotate,
            Self::Revoke { .. } => KeyWriteAction::Revoke,
            Self::Create { .. } => KeyWriteAction::Create,
        }
    }
}

/// Runs key-store writes off the UI thread and applies their result on the
/// foreground once the background task finishes.
pub(super) fn start_key_write(view: &mut AppView, cx: &mut Context<AppView>, write: KeyWrite) {
    if view.mcp_page.key_write_pending {
        return;
    }
    view.mcp_page.key_write_pending = true;
    let action = write.action();
    let data_root = view.data_root.clone();
    let repo = view.mcp_page.mcp_repo.clone();
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                match write {
                    KeyWrite::SetEnabled { id, grant } => match &repo {
                        Some(repo) => mcp::keys::set_client_key_enabled_in_repo(
                            repo,
                            &id,
                            grant.enabled,
                        ),
                        None => mcp::keys::update_client_key(&data_root, &id, grant),
                    }
                    .map(|()| None),
                    KeyWrite::UpdatePermissions { id, grant } => match &repo {
                        Some(_) => Err(AppError::new(
                            ErrorKind::Unsupported,
                            "统一存储尚未提供密钥权限更新接口",
                        )),
                        None => mcp::keys::update_client_key(&data_root, &id, grant),
                    }
                    .map(|()| None),
                    KeyWrite::Rotate { id } => match &repo {
                        Some(_) => Err(AppError::new(
                            ErrorKind::Unsupported,
                            "统一存储尚未提供密钥轮换接口",
                        )),
                        None => mcp::keys::rotate_client_key(&data_root, &id),
                    }
                    .map(Some),
                    KeyWrite::Revoke { id } => match &repo {
                        Some(repo) => mcp::keys::revoke_client_key_in_repo(repo, &id),
                        None => mcp::keys::revoke_client_key(&data_root, &id),
                    }
                    .map(|()| None),
                    KeyWrite::Create { grant } => match &repo {
                        Some(repo) => mcp::keys::create_client_key_in_repo(repo, grant),
                        None => mcp::keys::create_client_key(&data_root, grant),
                    }
                    .map(Some),
                }
            })
            .await;
        let _ = this.update(cx, |this, cx| {
            this.mcp_page.key_write_pending = false;
            this.mcp_page.invalidate_data();
            match result {
                Ok(token) => {
                    if matches!(action, KeyWriteAction::Create) {
                        this.mcp_page.editor_open = false;
                    }
                    if let Some(token) = token {
                        this.mcp_page.new_key = Some(token);
                    }
                    let message = match action {
                        KeyWriteAction::Enabled => {
                            pick(this.lang, "密钥状态已更新", "Key state updated")
                        }
                        KeyWriteAction::Permissions => {
                            pick(this.lang, "密钥权限已更新", "Key permissions updated")
                        }
                        KeyWriteAction::Rotate => pick(this.lang, "密钥已轮换", "Key rotated"),
                        KeyWriteAction::Revoke => pick(this.lang, "密钥已撤销", "Key revoked"),
                        KeyWriteAction::Create => pick(this.lang, "密钥已创建", "Key created"),
                    };
                    this.notify_toast(message, Tone::Green, cx);
                }
                Err(error) => this.notify_toast(error.to_string(), Tone::Red, cx),
            }
            cx.notify();
        });
    })
    .detach();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Expiry {
    Never,
    Days7,
    Days30,
    Days90,
}

impl Expiry {
    pub(super) fn days(self) -> Option<u16> {
        match self {
            Self::Never => None,
            Self::Days7 => Some(7),
            Self::Days30 => Some(30),
            Self::Days90 => Some(90),
        }
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Never, Lang::Zh) => "长期有效",
            (Self::Never, Lang::En) => "No expiry",
            (Self::Days7, Lang::Zh) => "7 天",
            (Self::Days7, Lang::En) => "7 days",
            (Self::Days30, Lang::Zh) => "30 天",
            (Self::Days30, Lang::En) => "30 days",
            (Self::Days90, Lang::Zh) => "90 天",
            (Self::Days90, Lang::En) => "90 days",
        }
    }

    pub(super) fn from_expiry_at(expires_at: Option<u64>) -> Self {
        const SEVEN_DAYS: u64 = 86_400 * 7;
        const EIGHT_DAYS: u64 = 86_400 * 8;
        const THIRTY_DAYS: u64 = 86_400 * 30;
        let Some(expires_at) = expires_at else {
            return Self::Never;
        };
        let remaining = expires_at.saturating_sub(mcp::now_unix());
        if remaining <= SEVEN_DAYS {
            Self::Days7
        } else if remaining >= EIGHT_DAYS && remaining <= THIRTY_DAYS {
            Self::Days30
        } else {
            Self::Days90
        }
    }
}

impl Capability {
    pub(super) fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::BrowseGames, Lang::Zh) => "浏览游戏与本地 Mod",
            (Self::BrowseGames, Lang::En) => "Browse games and local mods",
            (Self::ReadPlaysets, Lang::Zh) => "读取播放集",
            (Self::ReadPlaysets, Lang::En) => "Read playsets",
            (Self::WritePlaysets, Lang::Zh) => "修改播放集",
            (Self::WritePlaysets, Lang::En) => "Edit playsets",
            (Self::ReadSettings, Lang::Zh) => "读取设置",
            (Self::ReadSettings, Lang::En) => "Read settings",
            (Self::WriteSettings, Lang::Zh) => "修改设置",
            (Self::WriteSettings, Lang::En) => "Edit settings",
            (Self::ReadDraft, Lang::Zh) => "读取上传草稿",
            (Self::ReadDraft, Lang::En) => "Read upload draft",
            (Self::WriteDraft, Lang::Zh) => "修改上传草稿",
            (Self::WriteDraft, Lang::En) => "Edit upload draft",
            (Self::ReadWorkshop, Lang::Zh) => "读取工坊订阅",
            (Self::ReadWorkshop, Lang::En) => "Read workshop subscriptions",
            (Self::WriteWorkshop, Lang::Zh) => "订阅工坊条目",
            (Self::WriteWorkshop, Lang::En) => "Manage workshop subscriptions",
            (Self::ReadBackups, Lang::Zh) => "读取存档备份",
            (Self::ReadBackups, Lang::En) => "Read save backups",
            (Self::WriteBackups, Lang::Zh) => "管理存档备份",
            (Self::WriteBackups, Lang::En) => "Manage save backups",
            (Self::ReadMcpStatus, Lang::Zh) => "读取 MCP 状态",
            (Self::ReadMcpStatus, Lang::En) => "Read MCP status",
        }
    }
}

/// Page state owned by the shell.
pub(crate) struct McpPageState {
    pub(super) client: usize,
    pub(super) result_filter: ResultFilter,
    pub(super) tool_filter: Option<String>,
    pub(super) editor_open: bool,
    pub(super) editing: Option<String>,
    pub(super) draft_capabilities: Vec<Capability>,
    /// Exact expiry instant carried by the edited key. `None` means no expiry.
    /// Keeping the instant instead of a rounded bucket stops a permission edit
    /// from silently rewriting the key's remaining lifetime.
    pub(super) draft_expires_at: Option<u64>,
    pub(super) use_key_template: bool,
    pub(super) new_key: Option<String>,
    /// Whether the generated client configuration is expanded.
    pub(super) config_open: bool,
    /// Reveal of the generated configuration. The official collapsible owns
    /// the measured height while this slot fades its content.
    pub(super) config_motion: motion::MotionSlot,
    /// Status changes fade between the enabled, disabled and missing-helper
    /// states without restarting from zero when the switch is reversed.
    pub(super) service_motion: motion::MotionSlot,
    /// Background-loaded key list, kept across renders.
    pub(super) keys: Vec<KeyInfo>,
    pub(super) keys_error: Option<String>,
    /// Background-loaded call history, kept across renders.
    pub(super) calls: Vec<McpCallRecord>,
    pub(super) data_loaded: bool,
    pub(super) data_loading: bool,
    pub(super) data_generation: u64,
    pub(super) key_write_pending: bool,
    /// Unified MCP repository supplied by the application entry point.
    pub(super) mcp_repo: Option<McpRepo>,
}

impl Default for McpPageState {
    fn default() -> Self {
        Self {
            client: 0,
            result_filter: ResultFilter::All,
            tool_filter: None,
            editor_open: false,
            editing: None,
            draft_capabilities: vec![Capability::BrowseGames],
            draft_expires_at: None,
            use_key_template: true,
            new_key: None,
            config_open: true,
            config_motion: motion::MotionSlot::new("mcp-config-reveal"),
            service_motion: motion::MotionSlot::new("mcp-service-state"),
            keys: Vec::new(),
            keys_error: None,
            calls: Vec::new(),
            data_loaded: false,
            data_loading: false,
            data_generation: 0,
            key_write_pending: false,
            mcp_repo: None,
        }
    }
}

impl McpPageState {
    pub(crate) fn clear_key_preview(&mut self) {
        self.new_key = None;
    }

    /// The expiry bucket shown in the selector for the draft.
    pub(super) fn draft_expiry(&self) -> Expiry {
        Expiry::from_expiry_at(self.draft_expires_at)
    }

    /// Applies a picked expiry. Re-picking the bucket already shown keeps the
    /// original instant, so an untouched expiry is never rounded down.
    pub(super) fn set_draft_expiry(&mut self, expiry: Expiry) {
        if expiry != self.draft_expiry() {
            self.draft_expires_at = expiry.days().and_then(KeyGrant::expires_in_days);
        }
    }

    /// Reload the key list and call history after a mutation.
    pub(super) fn invalidate_data(&mut self) {
        self.data_loaded = false;
        self.data_loading = false;
        self.data_generation = self.data_generation.wrapping_add(1);
    }

    /// Switches this page from the legacy files to the unified MCP store.
    pub(crate) fn attach_mcp_store(&mut self, repo: McpRepo) {
        self.mcp_repo = Some(repo);
        self.invalidate_data();
    }
}
