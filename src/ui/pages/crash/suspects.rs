use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// Mods that only look responsible; never mixed with the evidence above.
    pub(super) fn crash_suspects(&self, report: &RecordAnalysis, cx: &mut Context<Self>) -> AnyElement {
        let suspects = collect_suspects(report);
        let count = suspects.len();
        self.crash_fold(CrashSection::Suspects, count, None, cx, |this, cx| {
            this.crash_suspects_body(&suspects, cx)
        })
    }

    pub(super) fn crash_suspects_body(&self, suspects: &[SuspectMod], cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let mut list = div().flex().flex_col();
        if suspects.is_empty() {
            return list
                .child(muted(pick(
                    lang,
                    "证据没有指向任何已安装或已知的 Mod。",
                    "No evidence points at a known or installed mod.",
                )))
                .into_any_element();
        }
        for (index, suspect) in suspects.iter().enumerate() {
            list = list.child(self.crash_suspect(suspect, index, cx));
        }
        list.into_any_element()
    }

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
            Lang::Zh => format!(
                "支持证据 {} 条· {}",
                suspect.evidence.len(),
                kinds.join("、")
            ),
            Lang::En => format!(
                "supported by {} evidence items · {}",
                suspect.evidence.len(),
                kinds.join(", ")
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .py_3()
            .border_b_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(styled_text(
                        entry.name.clone(),
                        TextKind::Body,
                        theme::TEXT(),
                        true,
                    ))
                    .child(badge(
                        confidence_label(&suspect.confidence, lang),
                        confidence_tone(&suspect.confidence),
                    )),
            )
            .child(muted(reasons))
            .when_some(ownership, |row, ownership| row.child(tiny(ownership)))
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
