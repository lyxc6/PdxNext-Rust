use crate::ui::shared::kit_select;
use super::model::*;
use super::prelude::*;
use crate::ui::shared::{kit_select_state, SelectOption};

const NO_PLAYSET_VALUE: &str = "";
const MANAGE_PLAYSETS_VALUE: &str = "__manage_playsets__";

impl AppView {
    /// Compact playset switcher under the launch actions, built on the official
    /// GPUI Kit `Select`. It lists only the PdxNext local playsets: the
    /// official launcher database is only ever an import source, never shown
    /// here. Activating a set reuses the Playsets page write path so the load
    /// file and the active row stay in sync.
    pub(super) fn home_playset_switcher(
        &mut self,
        lang: Lang,
        game: &crate::contracts::GameInstallation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font = self.typography.font_family.clone();
        let helper = (self.typography.helper() + 1.0).min(self.typography.button());
        let waiting = self.home_restoring || self.home_playset_pending;
        let mut options = Vec::with_capacity(self.playsets.len() + 2);
        options.push(SelectOption::new(
            NO_PLAYSET_VALUE,
            self.home_playset_name.as_deref()
                .filter(|_| waiting && self.home_owner_matches(game))
                .unwrap_or_else(|| pick(lang, "无播放集", "No playset")).to_owned(),
        ));
        let mut active_id: Option<String> = None;
        for set in self.playsets.iter().filter(|set| set.game_id == game.id) {
            if set.active {
                active_id = Some(set.id.clone());
            }
            options.push(SelectOption::new(set.id.clone(), set.name.clone()));
        }
        options.push(SelectOption::new(
            MANAGE_PLAYSETS_VALUE,
            pick(lang, "管理播放集…", "Manage playsets…"),
        ));
        let selected = Some(active_id.clone().unwrap_or_else(|| NO_PLAYSET_VALUE.to_string()));
        let interactions_enabled = !waiting;
        let registry = self.selects.clone();
        let select = kit_select(&kit_select_state(
            &registry,
            "home-playset",
            options,
            selected,
            window,
            cx,
            move |value, this, window, cx| {
                if this.home_restoring || this.home_playset_pending {
                    return;
                }
                if value == MANAGE_PLAYSETS_VALUE {
                    this.goto(Route::Playsets, window, cx);
                    return;
                }
                if value == NO_PLAYSET_VALUE {
                    this.apply_playset_op(
                        cx,
                        |service, game, _mods| {
                            service.clear_active(&game.id)?;
                            Ok::<_, AppError>(String::new())
                        },
                        "已停用播放集",
                        "Playset cleared",
                    );
                    return;
                }
                if active_id.as_deref() == Some(value.as_str()) {
                    return;
                }
                let id = value;
                this.apply_playset_op(
                    cx,
                    move |service, game, mods| {
                        let set = service.activate(&id, game, mods)?;
                        Ok::<_, AppError>(format!(
                            "「{}」已激活，{} 个启用 Mod 已写入加载配置",
                            set.name,
                            set.mods.iter().filter(|item| item.enabled).count()
                        ))
                    },
                    "播放集已激活",
                    "Playset activated",
                );
            },
        )).id("home-playset")
        .appearance(false)
        .min_w(px(160.0))
        .menu_width(px(240.0))
        .disabled(!interactions_enabled)
        .placeholder(pick(lang, "无播放集", "No playset"))
        .accessibility_label(pick(lang, "切换播放集", "Switch playset"));

        div()
            .mt(px(12.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .child(
                div()
                    .h(px(self.typography.control_height() + 2.0))
                    .pl_3()
                    .pr_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .bg(gpui::rgba(crate::ui::theme::GLASS_SURFACE_SOFT()))
                    .border_1()
                    .border_color(gpui::rgba(crate::ui::theme::GLASS_BORDER()))
                    .child(
                        Label::new(pick(lang, "播放集", "Playset"))
                            .font_family(font)
                            .text_color(gpui::rgb(home_painted(HOME_SECONDARY_FG_DISABLED)))
                            .text_size(px(helper))
                            .font_semibold(),
                    )
                    .child(div().min_w(px(160.0)).max_w(px(260.0)).child(select)),
            )
            .into_any_element()
    }
}
