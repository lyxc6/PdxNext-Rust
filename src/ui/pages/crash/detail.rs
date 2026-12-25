use super::prelude::*;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::Sizable as _;
use super::model::*;
use super::helpers::*;

/// How many copies of the same rule+file stay visible before folding.
const FOLD_LIMIT: usize = 3;

struct EvidenceGroup<'a> {
    key: String,
    items: Vec<&'a RecordEvidence>,
}

fn group_evidence<'a>(items: &[&'a RecordEvidence]) -> Vec<EvidenceGroup<'a>> {
    let mut groups: Vec<EvidenceGroup<'a>> = Vec::new();
    for item in items {
        let key = evidence_group_key(item);
        if !groups.iter().any(|group| group.key == key) {
            groups.push(EvidenceGroup {
                key,
                items: Vec::new(),
            });
        }
    }
    for group in &mut groups {
        for item in items {
            if evidence_group_key(item) == group.key {
                group.items.push(item);
            }
        }
    }
    groups
}

impl AppView {
    pub(super) fn crash_panel(
        &self,
        report: &RecordAnalysis,
        record: &CrashRecord,
        show_files: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.crash_page.panel {
            CrashPanel::Results => self.crash_results(report, record, show_files, cx),
            CrashPanel::Mods => self.crash_mods(report, cx),
            CrashPanel::Runtime => self.crash_runtime_panel(report, record, cx),
            CrashPanel::Troubleshooting => self.crash_troubleshooting(report, cx),
            CrashPanel::Report => self.crash_report_panel(report, record, cx),
        }
    }

    fn crash_results(
        &self,
        report: &RecordAnalysis,
        record: &CrashRecord,
        show_files: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let mut panel = div().w_full().flex().flex_col().gap_3();
        if report.scope.files_truncated > 0
            || report.truncated_logs > 0
            || report.scope.findings_truncated
        {
            panel = panel.child(self.crash_scope(report, lang));
        }
        let items: Vec<&RecordEvidence> = report.evidence.iter().collect();
        if items.is_empty() {
            panel = panel.child(card().child(muted(pick(
                lang,
                "本次扫描没有可用证据。没有证据只说明本次未识别到问题，不证明游戏没有崩溃。",
                "This scan found no usable evidence. Absence of evidence does not prove the game did not crash.",
            ))));
        } else {
            let mut list = div().w_full().flex().flex_col().gap_2();
            let mut evidence_index = 0usize;
            for group in group_evidence(&items) {
                let folded = group.items.len() > FOLD_LIMIT;
                let expanded = folded && self.crash_page.expanded_evidence.contains(&group.key);
                let shown: Vec<&&RecordEvidence> = if folded && !expanded {
                    group.items.iter().take(FOLD_LIMIT).collect()
                } else {
                    group.items.iter().collect()
                };
                for item in shown {
                    list = list.child(self.crash_evidence_card(item, "crash-evidence", evidence_index, cx));
                    evidence_index += 1;
                }
                if folded {
                    let key = group.key.clone();
                    let hidden = group.items.len() - FOLD_LIMIT;
                    let _already_hidden = self.crash_page.expanded_evidence.contains(&key);
                    list = list.child(
                        div()
                            .id(format!("crash-fold-row:{}", group.key))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(tiny(if expanded {
                                pick(lang, "已展开全部重复证据", "All repeated evidence expanded")
                            } else {
                                pick(lang, "相同规则与文件的重复证据", "Repeated evidence for the same rule and file")
                            }))
                            .child(action_button(
                                format!("crash-fold:{}", group.key),
                                if expanded {
                                    pick(lang, "折叠重复项", "Fold repeats")
                                } else {
                                    pick(lang, "展开其余", "Show remaining")
                                },
                                ButtonKind::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.toggle_crash_evidence(key.clone(), cx)
                                }),
                            ))
                            .when(!expanded && hidden > 0, |row| {
                                row.child(tiny(format!("+{hidden}")))
                            }),
                    );
                }
            }
            panel = panel.child(list);
        }
        if !report.advisories.is_empty() {
            let mut notices = div().w_full().flex().flex_col().gap_2();
            for (index, notice) in report.advisories.iter().enumerate() {
                notices = notices.child(
                    card()
                        .id(("crash-advisory", index))
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    match severity_tone(notice.severity) {
                                        BadgeTone::Green => Tag::success(),
                                        BadgeTone::Gold => Tag::warning(),
                                        BadgeTone::Red => Tag::danger(),
                                        BadgeTone::Blue => Tag::info(),
                                        BadgeTone::Accent => Tag::primary(),
                                        BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                                    }
                                    .small()
                                    .child(severity_label(notice.severity, lang)),
                                )
                                .child(styled_text(
                                    notice.summary.clone(),
                                    TextKind::Small,
                                    theme::TEXT(),
                                    true,
                                )),
                        )
                        .child(muted(notice.recommendation.clone()))
                        .child(clipped_line(
                            format!(
                                "{}:{}",
                                notice.path.to_string_lossy().replace('\\', "/"),
                                notice.line
                            ),
                            theme::MUTED(),
                            true,
                            false,
                        )),
                );
            }
            panel = panel.child(self.crash_group_title(
                pick(lang, "补充提示", "Additional notices"),
                report.advisories.len(),
            ))
            .child(notices);
        }
        if !report.supplements.is_empty() {
            let mut supplements = div().w_full().flex().flex_col().gap_2();
            for (index, supplement) in report.supplements.iter().enumerate() {
                let mut lines = div().w_full().flex().flex_col().gap_1().min_w_0();
                for (line_index, line) in supplement.evidence.iter().enumerate() {
                    let full = line.clone();
                    lines = lines.child(
                        div()
                            .id(format!("crash-supplement-line:{}:{line_index}", supplement.dedupe_key))
                            .min_w_0()
                            .w_full()
                            .tooltip(move |window, cx| {
                                Tooltip::new(short_hint(full.clone())).build(window, cx)
                            })
                            .child(
                                mono_muted(ellipsize(line, 150))
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .text_ellipsis(),
                            ),
                    );
                }
                supplements = supplements.child(
                    card()
                        .id(("crash-supplement", index))
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    Tag::custom(
                                        gpui::rgb(theme::PURPLE_SOFT()).into(),
                                        gpui::rgb(theme::PURPLE()).into(),
                                        gpui::rgb(theme::PURPLE()).into(),
                                    )
                                    .small()
                                    .child(supplement_source_label(supplement.source, lang)),
                                )
                                .child(
                                    match evidence_strength_tone(supplement.strength) {
                                        BadgeTone::Green => Tag::success(),
                                        BadgeTone::Gold => Tag::warning(),
                                        BadgeTone::Red => Tag::danger(),
                                        BadgeTone::Blue => Tag::info(),
                                        BadgeTone::Accent => Tag::primary(),
                                        BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                                    }
                                    .small()
                                    .child(evidence_strength_label(supplement.strength, lang)),
                                )
                                .child(styled_text(
                                    supplement.title.clone(),
                                    TextKind::Small,
                                    theme::TEXT(),
                                    true,
                                )),
                        )
                        .when(!supplement.summary.trim().is_empty(), |card| {
                            card.child(muted(supplement.summary.clone()))
                        })
                        .when(!supplement.evidence.is_empty(), |card| card.child(lines))
                        .when(!supplement.recommendation.trim().is_empty(), |card| {
                            card.child(tiny(supplement.recommendation.clone()))
                        }),
                );
            }
            panel = panel.child(self.crash_group_title(
                pick(lang, "补充分析", "Supplements"),
                report.supplements.len(),
            ))
            .child(supplements);
        }
        if !report.historical_evidence.is_empty() {
            let mut rows = div().w_full().flex().flex_col().gap_1();
            for (index, item) in report.historical_evidence.iter().enumerate() {
                rows = rows.child(self.crash_evidence_card(item, "crash-history", index, cx));
            }
            panel = panel
                .child(self.crash_group_title(
                    pick(lang, "历史记录证据", "Historical evidence"),
                    report.historical_evidence.len(),
                ))
                .child(rows);
        }
        if !report.unreadable.is_empty() {
            let mut rows = div().w_full().flex().flex_col().gap_1();
            for (index, (path, error)) in report.unreadable.iter().enumerate() {
                rows = rows.child(
                    div().id(("crash-unreadable", index)).child(styled_text(
                        format!(
                            "{} · {} · {error}",
                            pick(lang, "读取失败", "Read failed"),
                            path.to_string_lossy().replace('\\', "/")
                        ),
                        TextKind::Small,
                        theme::RED(),
                        false,
                    )),
                );
            }
            panel = panel.child(rows);
        }
        if show_files && !record.logs.is_empty() {
            panel = panel.child(self.crash_files(record, cx));
        }
        panel.into_any_element()
    }

    #[track_caller]
    fn crash_group_title(&self, title: &'static str, count: usize) -> AnyElement {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .pt_2()
            .child(
                div().flex_1().min_w_0().overflow_hidden().child(
                    section_label(self.lang, title, title)
                        .whitespace_nowrap()
                        .text_ellipsis(),
                ),
            )
            .child(div().flex_shrink_0().child(Tag::secondary().small().child(format!("{count}"))))
            .into_any_element()
    }

    fn crash_scope(&self, report: &RecordAnalysis, lang: Lang) -> AnyElement {
        let scope = &report.scope;
        let mut parts: Vec<String> = Vec::new();
        parts.push(format!(
            "{} {} · {} {} · {} {}",
            pick(lang, "发现", "found"),
            scope.files_discovered,
            pick(lang, "扫描", "scanned"),
            scope.files_scanned,
            pick(lang, "跳过", "skipped"),
            scope.files_skipped
        ));
        if scope.files_truncated > 0 || report.truncated_logs > 0 {
            parts.push(format!(
                "{} {}",
                pick(lang, "仅扫描尾部（大文件）", "tail-scanned large files"),
                scope.files_truncated.max(report.truncated_logs)
            ));
        }
        if report.skipped_logs > 0 {
            parts.push(format!("{} {}", pick(lang, "未扫描日志", "logs skipped"), report.skipped_logs));
        }
        if scope.findings_truncated {
            parts.push(pick(lang, "证据数量已达上限，结果有截断", "finding limit reached; truncated").to_string());
        }
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Tag::secondary().small().child(verdict_label(report.verdict, lang)))
            .child(tiny(parts.join(" · ")))
            .into_any_element()
    }

    fn crash_evidence_card(
        &self,
        item: &RecordEvidence,
        scope: &'static str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let path = item.path.clone();
        let location = evidence_location(item);
        let copy_location = location.clone();
        let title = if item.summary.trim().is_empty() {
            evidence_label(item.kind, lang).to_string()
        } else {
            item.summary.clone()
        };
        let mut positions = div().w_full().flex().flex_col().gap_1().min_w_0();
        for (ref_index, reference) in item.files.iter().enumerate() {
            let text = if reference.line > 0 {
                format!("{}:{}", reference.path.to_string_lossy().replace('\\', "/"), reference.line)
            } else {
                reference.path.to_string_lossy().replace('\\', "/")
            };
            let full = text.clone();
            positions = positions.child(
                div()
                    .min_w_0()
                    .w_full()
                    .id(format!("crash-evidence-path:{ref_index}:{text}"))
                    .child(
                        mono_muted(ellipsize(&text, PATH_CHARS))
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    )
                    .tooltip(move |window, cx| {
                        Tooltip::new(short_hint(full.clone())).build(window, cx)
                    }),
            );
        }
        if item.files.is_empty() {
            positions = positions.child(
                mono_muted(ellipsize(&location, PATH_CHARS + 24))
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_ellipsis(),
            );
        }
        let mut meta: Vec<String> = Vec::new();
        if item.occurrences > 0 {
            meta.push(format!(
                "{} {}",
                pick(lang, "出现", "occurrences"),
                item.occurrences
            ));
        }
        if !item.corroborated_by.is_empty() {
            meta.push(format!(
                "{} {}",
                pick(lang, "交叉印证", "corroborated by"),
                item.corroborated_by.len()
            ));
        }
        if item.line > 0 {
            meta.push(format!(
                "{} {}",
                pick(lang, "行", "line"),
                item.line
            ));
        }
        let mut card = card()
            .id((scope, index))
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        match evidence_strength_tone(item.strength) {
                            BadgeTone::Green => Tag::success(),
                            BadgeTone::Gold => Tag::warning(),
                            BadgeTone::Red => Tag::danger(),
                            BadgeTone::Blue => Tag::info(),
                            BadgeTone::Accent => Tag::primary(),
                            BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                        }
                        .small()
                        .child(evidence_strength_label(item.strength, lang)),
                    )
                    .child(
                        match severity_tone(item.severity) {
                            BadgeTone::Green => Tag::success(),
                            BadgeTone::Gold => Tag::warning(),
                            BadgeTone::Red => Tag::danger(),
                            BadgeTone::Blue => Tag::info(),
                            BadgeTone::Accent => Tag::primary(),
                            BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                        }
                        .small()
                        .child(severity_label(item.severity, lang)),
                    )
                    .child(
                        match evidence_tone(item.kind) {
                            BadgeTone::Green => Tag::success(),
                            BadgeTone::Gold => Tag::warning(),
                            BadgeTone::Red => Tag::danger(),
                            BadgeTone::Blue => Tag::info(),
                            BadgeTone::Accent => Tag::primary(),
                            BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                        }
                        .small()
                        .child(evidence_label(item.kind, lang)),
                    )
                    .child(styled_text(title, TextKind::Body, theme::TEXT(), true)),
            );
        if !meta.is_empty() {
            card = card.child(tiny(meta.join(" · ")));
        }
        if !item.sources.is_empty() {
            let script = item.sources.join(" · ");
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(tiny(pick(lang, "定位", "Location")))
                    .child(
                        mono_text(ellipsize(&script, PATH_CHARS))
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    )
                    .child(action_button(
                        format!("crash-copy-location:{}", item.id),
                        pick(lang, "复制", "Copy"),
                        ButtonKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.copy_crash_text(
                                copy_location.clone(),
                                pick(this.lang, "定位已复制", "Location copied"),
                                cx,
                            )
                        }),
                    )),
            );
        }
        card = card.child(positions);
        if !item.excerpt.trim().is_empty() {
            let excerpt = item.excerpt.clone();
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .bg(gpui::rgb(theme::BG()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(tiny(pick(lang, "原始行", "Raw line")))
                            .child(action_button(
                                format!("crash-copy-excerpt:{}", item.id),
                                pick(lang, "复制原文", "Copy line"),
                                ButtonKind::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.copy_crash_text(
                                        excerpt.clone(),
                                        pick(this.lang, "原始行已复制", "Line copied"),
                                        cx,
                                    )
                                }),
                            )),
                    )
                    .child(
                        mono_text(ellipsize(&item.excerpt, 220))
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis(),
                    ),
            );
        }
        card = card.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(tiny(pick(lang, "候选 Mod", "Candidate mods")))
                .child(candidates_line(item, lang, 40))
                .child(action_button(
                    format!("crash-preview-evidence:{}", item.id),
                    pick(lang, "预览原日志", "Preview log"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| this.preview_crash_log(path.clone(), cx)),
                )),
        );
        if !item.recommendation.trim().is_empty() {
            card = card.child(tiny(format!(
                "{} · {}",
                pick(lang, "建议", "Advice"),
                item.recommendation
            )));
        }
        card.into_any_element()
    }

    fn crash_mods(&self, report: &RecordAnalysis, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let suspects = collect_suspects(report);
        let conflicts = conflict_evidence(report);
        let runtime = self.crash_page.runtime.as_ref();
        let mut panel = div().w_full().flex().flex_col().gap_3();
        match runtime {
            None => {
                panel = panel.child(card().child(muted(pick(
                    lang,
                    "未知：读取未完成。尚不能比较当前播放集与 Mod 库。",
                    "Unknown: not loaded yet. The active playset cannot be compared with the Mod library.",
                ))));
            }
            Some(facts) => {
                if let Some(summary) = conflict_summary(Some(facts), lang) {
                    panel = panel.child(card().gap_2().child(section_label(
                        lang,
                        "当前播放集与 Mod 库",
                        "Active playset vs Mod library",
                    ))
                    .child(styled_text(summary, TextKind::Small, theme::TEXT(), true))
                    .when_some(facts.active_playset.clone(), |card, name| {
                        card.child(tiny(format!(
                            "{} · {} {}",
                            name,
                            facts.active_enabled,
                            pick(lang, "个已启用", "enabled")
                        )))
                    })
                    .when_some(facts.diff.as_ref(), |card, diff| {
                        let mut lines = div().w_full().flex().flex_col().gap_1();
                        for (index, entry) in diff.needs_attention().take(12).enumerate() {
                            lines = lines.child(
                                div()
                                    .id(("crash-diff-entry", index))
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        match mod_diff_state_tone(entry.state) {
                                            BadgeTone::Green => Tag::success(),
                                            BadgeTone::Gold => Tag::warning(),
                                            BadgeTone::Red => Tag::danger(),
                                            BadgeTone::Blue => Tag::info(),
                                            BadgeTone::Accent => Tag::primary(),
                                            BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                                        }
                                        .small()
                                        .child(mod_diff_state_label(entry.state, lang)),
                                    )
                                    .child(styled_text(
                                        entry.display_name.clone(),
                                        TextKind::Small,
                                        theme::TEXT(),
                                        false,
                                    ))
                                    .child(mono_muted(ellipsize(&entry.mod_id, PATH_CHARS))),
                            );
                        }
                        if let Some(matches) = diff.order_matches {
                            lines = lines.child(tiny(if matches {
                                pick(lang, "加载顺序与播放集一致", "Load order matches the playset").to_string()
                            } else {
                                pick(lang, "加载顺序与播放集不同", "Load order differs from the playset").to_string()
                            }));
                        }
                        card.child(lines)
                    })
                    .when_some(facts.error.clone(), |card, error| {
                        card.child(styled_text(error, TextKind::Tiny, theme::GOLD(), false))
                    }));
                } else {
                    panel = panel.child(card().child(muted(match &facts.error {
                        Some(error) => format!(
                            "{} · {error}",
                            pick(lang, "未知：无法读取激活播放集", "Unknown: could not read the active playset")
                        ),
                        None => pick(
                            lang,
                            "未知：尚无激活播放集记录",
                            "Unknown: no active playset recorded",
                        )
                        .to_string(),
                    })));
                }
            }
        }
        if !conflicts.is_empty() {
            panel = panel.child(self.crash_group_title(
                pick(lang, "数据库覆盖冲突", "Database override conflicts"),
                conflicts.len(),
            ));
            for (index, item) in conflicts.into_iter().enumerate() {
                panel = panel.child(self.crash_evidence_card(item, "crash-conflict", index, cx));
            }
            panel = panel.child(tiny(pick(
                lang,
                "数据库覆盖只是冲突观察，不等于已证实崩溃原因。",
                "A database override is a conflict observation, not a proven crash cause.",
            )));
        }
        panel = panel.child(self.crash_group_title(
            pick(lang, "疑似 Mod（按证据归并）", "Suspect mods (grouped by evidence)"),
            suspects.len(),
        ));
        if suspects.is_empty() {
            panel = panel.child(card().child(muted(pick(
                lang,
                "未知：本次证据没有指向任何已安装或已知的 Mod，不代表没有 Mod 参与。",
                "Unknown: no evidence pointed at an installed or known mod; this does not rule mods out.",
            ))));
        } else {
            for (index, suspect) in suspects.iter().enumerate() {
                panel = panel.child(self.crash_suspect(suspect, index, cx));
            }
        }
        panel.into_any_element()
    }

    fn crash_runtime_panel(
        &self,
        report: &RecordAnalysis,
        record: &CrashRecord,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let runtime = self.crash_page.runtime.as_ref();
        let mut panel = div().w_full().flex().flex_col().gap_3();
        if self.crash_page.runtime_loading {
            panel = panel.child(
                loading_state(pick(lang, "正在读取运行快照…", "Reading run snapshot…"))
                    .into_any_element(),
            );
        }
        panel = panel.child(
            card()
                .w_full()
                .gap_2()
                .child(section_label(lang, "启动与本机加载文件", "Launch and local load file"))
                .children(runtime_facts(runtime, lang).into_iter().enumerate().map(|(index, fact)| {
                    let tone = fact.tone.colors().1;
                    div()
                        .id(("crash-runtime-fact", index))
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_start()
                        .justify_between()
                        .gap_3()
                        .min_w_0()
                        .child(tiny(fact.label))
                        .child(
                            div().min_w_0().flex_1().child(
                                styled_text(fact.value, TextKind::Small, tone, true)
                                    .text_right(),
                            ),
                        )
                }))
                .when_some(runtime.and_then(|facts| facts.error.clone()), |card, error| {
                    card.child(styled_text(error, TextKind::Tiny, theme::GOLD(), false))
                })
                .when_some(
                    runtime.and_then(|facts| facts.session.as_ref()),
                    |card, session| {
                        card.child(tiny(format!(
                            "{} · {}",
                            pick(lang, "启动时间", "Launched at"),
                            session.started_at
                        )))
                    },
                ),
        );
        panel = panel.child(
            card()
                .w_full()
                .gap_2()
                .child(section_label(lang, "分析范围", "Analysis scope"))
                .child(muted(format!(
                    "{} {} · {} {} · {} {} · {} {}",
                    pick(lang, "扫描文件", "files scanned"),
                    report.scope.files_scanned,
                    pick(lang, "读取字节", "bytes read"),
                    report.scope.bytes_read,
                    pick(lang, "截断", "truncated"),
                    report.scope.files_truncated.max(report.truncated_logs),
                    pick(lang, "读取失败", "unreadable"),
                    report.unreadable.len()
                )))
                .child(tiny(match record.kind {
                    RecordKind::CrashBundle => {
                        pick(lang, "崩溃包记录", "Crash bundle record")
                    }
                    RecordKind::CurrentLogs => {
                        pick(lang, "当前日志记录", "Current logs record")
                    }
                })),
        );
        let history = runtime.map(|facts| facts.run_history.as_slice()).unwrap_or(&[]);
        let history_error = runtime.and_then(|facts| facts.run_history_error.clone());
        panel = panel.child(
            card()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(section_label(lang, "运行历史", "Run history"))
                        .child(Tag::secondary().small().child(format!("{}", history.len()))),
                )
                .when_some(history_error, |card, error| {
                    card.child(styled_text(error, TextKind::Tiny, theme::GOLD(), false))
                })
                .when(history.is_empty(), |card| {
                    card.child(muted(pick(
                        lang,
                        "未知：尚无经排障服务记录的成功或失败运行，不能对比运行变化。",
                        "Unknown: no successful or failed run recorded by the troubleshooting service yet, so run changes cannot be compared.",
                    )))
                })
                .when(!history.is_empty(), |card| {
                    let mut rows = div().w_full().flex().flex_col().gap_2();
                    for (index, run) in history.iter().take(8).enumerate() {
                        let mut line = div()
                            .id(("crash-run-history", index))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .py_2()
                            .border_b_1()
                            .border_color(gpui::rgb(theme::BORDER_SOFT()))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(styled_text(
                                        run.playset_name.clone(),
                                        TextKind::Small,
                                        theme::TEXT(),
                                        true,
                                    ))
                                    .child(tiny(run.captured_at.clone()))
                                    .child(tiny(format!(
                                        "{} {}",
                                        run.mods.len(),
                                        pick(lang, "个 Mod", "mods")
                                    ))),
                            );
                        for (warning_index, warning) in run.warnings.iter().take(2).enumerate() {
                            line = line.child(
                                div()
                                    .id(("crash-run-warning", warning_index))
                                    .child(tiny(format!(
                                        "{} · {warning}",
                                        pick(lang, "采集缺口", "Capture gap")
                                    ))),
                            );
                        }
                        rows = rows.child(line);
                    }
                    card.child(rows)
                })
                .when(history.len() > 8, |card| {
                    card.child(tiny(format!(
                        "{} {}",
                        pick(lang, "仅显示最近", "Showing latest"),
                        pick(lang, "8 条", "8 runs")
                    )))
                }),
        );
        panel.into_any_element()
    }

    fn crash_troubleshooting(&self, report: &RecordAnalysis, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let runtime = self.crash_page.runtime.as_ref();
        let mut panel = div().w_full().flex().flex_col().gap_3();
        if let Some(error) = runtime.and_then(|facts| facts.troubleshoot_error.clone()) {
            panel = panel.child(card().child(styled_text(
                format!(
                    "{} · {error}",
                    pick(lang, "读取排障会话失败", "Could not read troubleshooting sessions")
                ),
                TextKind::Small,
                theme::GOLD(),
                false,
            )));
        }
        if let Some(facts) = runtime {
            let sessions = &facts.troubleshoot_sessions;
            if sessions.is_empty() {
                panel = panel.child(card().gap_2().child(section_label(
                    lang,
                    "暂无排障会话",
                    "No troubleshooting session",
                )).child(muted(pick(
                    lang,
                    "本机尚未记录排障助手会话。排障需要独立副本播放集，并经你确认后逐步试跑；这里不会自动开始任何试验。",
                    "No troubleshooting session is recorded locally yet. Troubleshooting needs an independent copy playset and explicit confirmation before any trial; nothing starts automatically here.",
                )))
                .child(action_button(
                    "crash-goto-playsets",
                    pick(lang, "打开播放集，准备独立副本", "Open playsets to prepare a copy"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, window, cx| this.goto(Route::Playsets, window, cx)),
                )));
            } else {
                for (index, session) in sessions.iter().enumerate() {
                    let plan = crate::crash::troubleshoot::plan_action(session).ok();
                    let plan_text = match plan {
                        Some(crate::crash::troubleshoot::PlanAction::Trial(trial)) => format!(
                            "{} {} · {} {} · {} {}",
                            pick(lang, "下一步试验", "Next trial"),
                            trial_kind_label(trial.kind, lang),
                            pick(lang, "启用组", "groups enabled"),
                            trial.enabled_groups.len(),
                            pick(lang, "启用 Mod", "mods enabled"),
                            trial.enabled_mod_ids.len()
                        ),
                        Some(crate::crash::troubleshoot::PlanAction::NeedCombinationReview { group_indices }) => format!(
                            "{} · {} {}",
                            pick(lang, "需要复核组合结果", "Combination review needed"),
                            group_indices.len(),
                            pick(lang, "个候选组", "candidate groups")
                        ),
                        Some(crate::crash::troubleshoot::PlanAction::ReduceCandidates { group_indices }) => format!(
                            "{} · {} {}",
                            pick(lang, "需要缩小候选", "Reduce candidates"),
                            group_indices.len(),
                            pick(lang, "个候选组", "candidate groups")
                        ),
                        Some(crate::crash::troubleshoot::PlanAction::Unresolved { message }) => {
                            message
                        }
                        Some(crate::crash::troubleshoot::PlanAction::Stop) | None => {
                            pick(lang, "当前没有可执行的下一步试验", "No next trial is currently available").to_string()
                        }
                    };
                    let mut card = card()
                        .id(("crash-session", index))
                        .w_full()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(section_label(
                                    lang,
                                    "排障会话",
                                    "Troubleshooting session",
                                ))
                                .child(
                                    match session_status_tone(session.status) {
                                        BadgeTone::Green => Tag::success(),
                                        BadgeTone::Gold => Tag::warning(),
                                        BadgeTone::Red => Tag::danger(),
                                        BadgeTone::Blue => Tag::info(),
                                        BadgeTone::Accent => Tag::primary(),
                                        BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                                    }
                                    .small()
                                    .child(session_status_label(session.status, lang)),
                                )
                                .when(session.has_independent_copy(), |row| {
                                    row.child(
                                        Tag::success()
                                            .small()
                                            .child(pick(lang, "独立副本", "Independent copy")),
                                    )
                                }),
                        )
                        .when(lang == Lang::Zh, |card| {
                            card.child(muted(session.headline_zh()))
                        })
                        .child(tiny(format!(
                            "{} · {} {}/{}",
                            session.source_playset_name,
                            pick(lang, "已完成试验", "trials done"),
                            session.history.len(),
                            session.trial_seq
                        )))
                        .child(tiny(format!(
                            "{} · {plan_text}",
                            pick(lang, "分组", "Groups")
                        )))
                        .child(tiny(format!(
                            "{} {} · {} {}",
                            pick(lang, "已排除", "ruled out"),
                            session.history.iter().filter(|trial| trial.verdict == crate::crash::troubleshoot::TrialVerdict::Normal).count(),
                            pick(lang, "仍崩溃", "still crashes"),
                            session.history.iter().filter(|trial| trial.verdict == crate::crash::troubleshoot::TrialVerdict::StillCrashes).count()
                        )));
                    if !session.findings.is_empty() {
                        let names = session
                            .findings
                            .iter()
                            .flat_map(|finding| finding.names.iter().cloned())
                            .collect::<Vec<_>>()
                            .join("、");
                        card = card.child(tiny(format!(
                            "{} · {names}",
                            pick(lang, "候选（仍建议复核）", "Candidates (review still advised)")
                        )));
                    }
                    if !session.warnings.is_empty() {
                        let mut warnings = div().w_full().flex().flex_col().gap_1();
                        for (warning_index, warning) in session.warnings.iter().take(3).enumerate() {
                            warnings = warnings.child(
                                div()
                                    .id(("crash-session-warning", warning_index))
                                    .child(tiny(format!(
                                        "{} · {warning}",
                                        pick(lang, "依赖告警", "Dependency warning")
                                    ))),
                            );
                        }
                        card = card.child(warnings);
                    }
                    panel = panel.child(card);
                }
                panel = panel.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .child(action_button(
                            "crash-goto-playsets",
                            pick(lang, "在播放集中继续排障", "Continue in playsets"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, window, cx| this.goto(Route::Playsets, window, cx)),
                        ))
                        .child(action_button(
                            "crash-goto-mod-library",
                            pick(lang, "去 Mod 库核对", "Check in Mod library"),
                            ButtonKind::Ghost,
                            cx.listener(|this, _, window, cx| this.goto(Route::ModLibrary, window, cx)),
                        )),
                );
            }
        } else {
            panel = panel.child(
                loading_state(pick(lang, "正在读取排障记录…", "Reading troubleshooting records…"))
                    .into_any_element(),
            );
        }
        let suspects = collect_suspects(report);
        if !suspects.is_empty() {
            panel = panel.child(card().gap_2().child(section_label(
                lang,
                "来自本次分析的隔离建议",
                "Isolation advice from this analysis",
            )).child(muted(pick(
                lang,
                "以下 Mod 来自证据关联。隔离验证应在播放集中手动创建副本后逐步进行，本页不执行启动或改写。",
                "These mods come from evidence correlation. Isolation must be done step by step in a manual playset copy; this page never launches or rewrites.",
            ))).child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .children(suspects.iter().take(4).map(|suspect| {
                        Tag::secondary().small().child(suspect.entry.name.clone())
                    })),
            ));
        }
        panel.into_any_element()
    }

    fn crash_report_panel(
        &self,
        report: &RecordAnalysis,
        record: &CrashRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let _ = report;
        match &self.crash_page.report {
            Some(rendered) if !rendered.markdown.trim().is_empty() => {
                let text = rendered.markdown.clone();
                let copy_text = text.clone();
                let mut panel = div().w_full().flex().flex_col().gap_3().child(
                    card()
                        .w_full()
                        .gap_2()
                        .child(section_label(lang, "技术报告（已脱敏）", "Technical report (redacted)"))
                        .child(muted(pick(
                            lang,
                            "报告完全在本机生成，导出前已隐去用户目录等敏感路径；不含原始日志上传。",
                            "Generated locally; sensitive paths are redacted. Nothing is uploaded.",
                        )))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .child(action_button(
                                    "crash-copy-report",
                                    pick(lang, "复制报告", "Copy report"),
                                    ButtonKind::Primary,
                                    cx.listener(move |this, _, _, cx| {
                                        this.copy_crash_text(
                                            copy_text.clone(),
                                            pick(this.lang, "技术报告已复制", "Report copied"),
                                            cx,
                                        )
                                    }),
                                )),
                        ),
                );
                let _ = record;
                panel = panel.child(
                    div()
                        .id("crash-report-body")
                        .w_full()
                        .p_3()
                        .rounded_md()
                        .bg(gpui::rgb(theme::BG()))
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .overflow_x_scroll()
                        .child(mono_text(text).text_size(px(theme::typography().helper()))),
                );
                panel.into_any_element()
            }
            _ => card()
                .child(muted(pick(
                    lang,
                    "未知：技术报告尚未生成，稍后重试或点击分析。",
                    "Unknown: the technical report has not been generated yet.",
                )))
                .into_any_element(),
        }
    }

    fn crash_files(&self, record: &CrashRecord, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let paths = record
            .logs
            .iter()
            .map(|log| log.path.to_string_lossy().replace('\\', "/"))
            .collect::<Vec<_>>();
        let mut list = div().w_full().flex().flex_col().gap_2().child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label(lang, "记录文件", "Record files"))
                .child(Tag::secondary().small().child(format!("{}", record.logs.len())))
                .child(action_button(
                    "crash-copy-all-paths",
                    pick(lang, "复制全部路径", "Copy all paths"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        let text = paths.join("\n");
                        this.copy_crash_text(
                            text,
                            pick(this.lang, "路径已复制", "Paths copied"),
                            cx,
                        )
                    }),
                )),
        );
        for (index, log) in record.logs.iter().enumerate() {
            let path = log.path.clone();
            let text = log.path.to_string_lossy().replace('\\', "/");
            let full = text.clone();
            list = list.child(
                ListItem::new(("crash-source-file", index))
                    .px_2()
                    .rounded_md()
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.preview_crash_log(path.clone(), cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(tiny(log.kind.clone()))
                            .child(
                                mono_muted(ellipsize(&text, PATH_CHARS))
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis(),
                            )
                            .child(tiny(format_size(log.size_bytes))),
                    )
                    .tooltip(move |window, cx| {
                        Tooltip::new(short_hint(full.clone())).build(window, cx)
                    }),
            );
        }
        list.into_any_element()
    }
}

fn session_status_label(
    status: crate::crash::troubleshoot::SessionStatus,
    lang: Lang,
) -> &'static str {
    use crate::crash::troubleshoot::SessionStatus as Status;
    match (status, lang) {
        (Status::Ready, Lang::Zh) => "准备就绪",
        (Status::Ready, Lang::En) => "Ready",
        (Status::AwaitingResult, Lang::Zh) => "等待试跑结果",
        (Status::AwaitingResult, Lang::En) => "Awaiting result",
        (Status::Paused, Lang::Zh) => "已暂停",
        (Status::Paused, Lang::En) => "Paused",
        (Status::NeedsReview, Lang::Zh) => "需要复核",
        (Status::NeedsReview, Lang::En) => "Needs review",
        (Status::Completed, Lang::Zh) => "已完成",
        (Status::Completed, Lang::En) => "Completed",
        (Status::Aborted, Lang::Zh) => "已中止",
        (Status::Aborted, Lang::En) => "Aborted",
        (Status::Restored, Lang::Zh) => "已恢复",
        (Status::Restored, Lang::En) => "Restored",
    }
}

fn session_status_tone(status: crate::crash::troubleshoot::SessionStatus) -> BadgeTone {
    use crate::crash::troubleshoot::SessionStatus as Status;
    match status {
        Status::Ready => BadgeTone::Neutral,
        Status::AwaitingResult => BadgeTone::Gold,
        Status::Paused => BadgeTone::Neutral,
        Status::NeedsReview => BadgeTone::Gold,
        Status::Completed | Status::Restored => BadgeTone::Green,
        Status::Aborted => BadgeTone::Red,
    }
}

fn trial_kind_label(kind: crate::crash::troubleshoot::TrialKind, lang: Lang) -> &'static str {
    use crate::crash::troubleshoot::TrialKind as Kind;
    match (kind, lang) {
        (Kind::Reproduce, Lang::Zh) => "复现",
        (Kind::Reproduce, Lang::En) => "Reproduce",
        (Kind::Bisect, Lang::Zh) => "二分",
        (Kind::Bisect, Lang::En) => "Bisect",
        (Kind::Combination, Lang::Zh) => "组合验证",
        (Kind::Combination, Lang::En) => "Combination",
        (Kind::Stability, Lang::Zh) => "稳定性复核",
        (Kind::Stability, Lang::En) => "Stability",
    }
}
