use super::prelude::*;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::Sizable as _;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// One mod merged from every evidence item that pointed at it. The card
    /// states what was observed and never turns correlation into a verdict.
    pub(super) fn crash_suspect(
        &self,
        suspect: &SuspectMod,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let entry = suspect.entry.clone();
        let entry_id = entry.id.clone();
        let copy_id = entry.id.clone();
        let folder_entry = entry.clone();
        let in_library = self
            .mods
            .iter()
            .any(|row| row.id.eq_ignore_ascii_case(&entry.id));
        let can_open_folder = entry.path.is_some() || entry.archive_path.is_some();
        let reasons = suspect
            .reasons
            .iter()
            .map(|reason| describe_match(reason, lang))
            .collect::<Vec<_>>()
            .join(" · ");
        let ownership = suspect_ownership(&suspect.entry, lang);
        let mut kinds: Vec<&'static str> = Vec::new();
        for kind in &suspect.evidence {
            let label = evidence_label(*kind, lang);
            if !kinds.contains(&label) {
                kinds.push(label);
            }
        }
        let support = match lang {
            Lang::Zh => format!("支持证据 {} 条 · {}", suspect.evidence.len(), kinds.join("、")),
            Lang::En => format!(
                "supported by {} evidence items · {}",
                suspect.evidence.len(),
                kinds.join(", ")
            ),
        };
        card()
            .id(("crash-suspect", index))
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(styled_text(
                        entry.name.clone(),
                        TextKind::Body,
                        theme::TEXT(),
                        true,
                    ))
                    .child(
                        match confidence_tone(&suspect.confidence) {
                            BadgeTone::Green => Tag::success(),
                            BadgeTone::Gold => Tag::warning(),
                            BadgeTone::Red => Tag::danger(),
                            BadgeTone::Blue => Tag::info(),
                            BadgeTone::Accent => Tag::primary(),
                            BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                        }
                        .small()
                        .child(confidence_label(&suspect.confidence, lang)),
                    )
                    .when(!can_open_folder, |row| {
                        row.child(
                            Tag::secondary()
                                .small()
                                .child(pick(lang, "目录未知", "Folder unknown")),
                        )
                    }),
            )
            .when(!reasons.is_empty(), |card| card.child(muted(reasons)))
            .when_some(ownership, |card, ownership| card.child(tiny(ownership)))
            .child(tiny(support))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when(in_library, |actions| {
                        actions.child(action_button(
                            format!("crash-mod-details:{index}"),
                            pick(lang, "查看 Mod", "View mod"),
                            ButtonKind::Ghost,
                            cx.listener(move |this, _, window, cx| {
                                this.open_crash_mod(entry_id.clone(), window, cx);
                            }),
                        ))
                    })
                    .when(can_open_folder, |actions| {
                        actions.child(action_button(
                            format!("crash-mod-directory:{index}"),
                            pick(lang, "打开 Mod 目录", "Open mod folder"),
                            ButtonKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.open_crash_mod_folder(&folder_entry, cx);
                            }),
                        ))
                    })
                    .child(action_button(
                        format!("crash-mod-copy:{index}"),
                        pick(lang, "复制 Mod ID", "Copy mod id"),
                        ButtonKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.copy_crash_text(
                                copy_id.clone(),
                                pick(this.lang, "Mod ID 已复制", "Mod id copied"),
                                cx,
                            )
                        }),
                    )),
            )
            .into_any_element()
    }
}
