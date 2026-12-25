use super::*;
use crate::contracts::{AppError, ErrorKind};
use crate::settings::{AppSettings, OpenAiTranslator};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::menu::PopupMenuItem;
use std::sync::{Arc, atomic::Ordering};
use html5ever::tendril::TendrilSink;
use markdown::mdast::Node;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

#[derive(Default)]
pub(super) struct DetailTranslation {
    completed: HashMap<String, Option<String>>,
    issue: Option<TranslationIssue>,
    task: Option<Task<()>>,
}

enum TranslationIssue {
    Off,
    UnsupportedProvider,
    Configuration(AppError),
    Request { error: AppError, remaining: Vec<String> },
}

impl TranslationIssue {
    fn for_settings(settings: &AppSettings) -> Option<Self> {
        match settings.translation_engine.as_str() {
            "off" => Some(Self::Off),
            "auto" | "google_free" => None,
            "openai" => OpenAiTranslator::from_settings(settings).err().map(Self::Configuration),
            _ => Some(Self::UnsupportedProvider),
        }
    }

    fn message(&self, lang: Lang) -> &str {
        match self {
            Self::Off => pick(lang, "翻译已关闭。可在设置的「内容翻译」中开启。", "Translation is off. Enable it under Content translation in Settings."),
            Self::UnsupportedProvider => pick(lang, "工坊翻译不支持当前服务。请在设置的「内容翻译」中选择 Google 或 OpenAI 兼容服务。", "Workshop translation does not support the selected service. Choose Google or an OpenAI-compatible service under Content translation in Settings."),
            Self::Configuration(error) => match error.message.split_once(" / ") {
                Some((zh, en)) => match lang {
                    Lang::Zh => zh,
                    Lang::En => en,
                },
                None => &error.message,
            },
            Self::Request { error, .. } => match error.kind {
                ErrorKind::Network | ErrorKind::Io => pick(lang, "暂时无法连接翻译服务。可重试仍未翻译的内容。", "The translation service is unavailable. Retry the untranslated content."),
                _ => pick(lang, "翻译服务未返回可用的译文。可重试仍未翻译的内容。", "The translation service did not return usable text. Retry the untranslated content."),
            },
        }
    }
}

impl DetailTranslation {
    pub(super) fn busy(&self) -> bool {
        self.task.is_some()
    }
}

pub(super) fn paradox_translate_item(
    weak: WeakEntity<AppView>,
    lang: Lang,
    translating: bool,
    loading: bool,
) -> PopupMenuItem {
    PopupMenuItem::new(if translating {
        pick(lang, "正在翻译…", "Translating…")
    } else {
        pick(lang, "翻译本页", "Translate this page")
    })
    .disabled(translating || loading)
    .on_click(move |_, _, cx| {
        let _ = weak.update(cx, |this, cx| this.translate_paradox_detail(cx));
    })
}

impl AppView {
    pub(super) fn translate_paradox_detail(&mut self, cx: &mut Context<Self>) {
        let ui = &self.workshop_ui.paradox;
        let Some(item) = &ui.detail else { return };
        let mut text = vec![item.name.trim().to_owned()];
        if ui.versions.open {
            if let Some(change) = ui.versions.expanded_change(item) {
                text.extend(markdown_segments(&change.description));
            }
        } else {
            text.extend(markdown_segments(&item.description));
            text.extend(ui.discussion.translation_segments());
            for change in ui.versions.visible_changes(item) {
                text.extend(markdown_segments(&change.description));
            }
        }
        self.translate_paradox_segments(text, cx);
    }

    fn translate_paradox_segments(&mut self, text: Vec<String>, cx: &mut Context<Self>) {
        let ui = &mut self.workshop_ui.paradox;
        if ui.translation.busy() || ui.detail_loading {
            return;
        }
        if let Some(issue) = TranslationIssue::for_settings(&self.settings) {
            ui.translation.issue = Some(issue);
            cx.notify();
            return;
        }
        let settings = Arc::new(self.settings.clone());
        let translation_epoch = Arc::clone(&self.workshop_ui.translation_epoch);
        let translation = translation_epoch.load(Ordering::Relaxed);
        let is_current = move || translation_epoch.load(Ordering::Relaxed) == translation;
        let mut seen = HashSet::new();
        let pending: Vec<_> = text
            .into_iter()
            .filter(|text| !text.is_empty() && !ui.translation.completed.contains_key(text))
            .filter(|text| seen.insert(text.clone()))
            .collect();
        if pending.is_empty() {
            return;
        }
        let epoch = ui.epoch;
        let detail_epoch = ui.detail_epoch;
        let cache = self.data_root.join("workshop-cache");
        ui.translation.issue = None;
        ui.translation.task = Some(cx.spawn(async move |view, cx| {
            let mut pending = pending.into_iter();
            let mut failed = Vec::new();
            let mut first_error = None;
            while let Some(source) = pending.next() {
                let input = source.clone();
                let cache = cache.clone();
                let settings = Arc::clone(&settings);
                let guard = is_current.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        workshop::translate_workshop_text_while(&cache, &input, &settings, guard)
                    })
                    .await;
                let current = view
                    .update(cx, |this, cx| {
                        if !is_current()
                            || !this.paradox_request_current(epoch)
                            || this.workshop_ui.paradox.detail_epoch != detail_epoch
                        {
                            return false;
                        }
                        if let Ok(translated) = &result {
                            let translated = (translated.trim() != source).then(|| translated.clone());
                            this.workshop_ui.paradox.translation.completed.insert(source.clone(), translated);
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !current {
                    break;
                }
                if let Err(error) = result {
                    let unavailable = matches!(error.kind, ErrorKind::Network | ErrorKind::Io);
                    first_error.get_or_insert(error);
                    failed.push(source);
                    if unavailable {
                        failed.extend(pending);
                        break;
                    }
                }
            }
            let _ = view.update(cx, |this, cx| {
                let ui = &mut this.workshop_ui.paradox;
                if is_current() && ui.epoch == epoch && ui.detail_epoch == detail_epoch {
                    ui.translation.issue = first_error.map(|error| TranslationIssue::Request { error, remaining: failed });
                    ui.translation.task = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn paradox_markdown_translation(
        &self,
        markdown: &str,
    ) -> Option<Div> {
        let state = &self.workshop_ui.paradox.translation;
        if state.completed.is_empty() {
            return None;
        }
        let mut lines = markdown_segments(markdown)
            .into_iter()
            .filter_map(|source| self.paradox_translation_line(&source))
            .peekable();
        lines.peek()?;
        Some(div().flex().flex_col().gap_2().children(lines))
    }

    pub(super) fn paradox_translation_line(&self, source: &str) -> Option<Div> {
        let state = &self.workshop_ui.paradox.translation;
        let translated = state.completed.get(source.trim())?.as_ref()?;
        Some(div()
            .whitespace_normal()
            .text_size(px(theme::typography().body()))
            .text_color(rgb(theme::MUTED()))
            .child(translated.clone()))
    }

    pub(super) fn paradox_translation_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let issue = self.workshop_ui.paradox.translation.issue.as_ref()?;
        let lang = self.lang;
        let id = "paradox-translation-notice";
        let message = issue.message(lang).to_owned();
        let notice = match issue {
            TranslationIssue::Request { .. } => Alert::error(id, message),
            _ => Alert::warning(id, message),
        };
        let mut row = div().flex().flex_col().gap_2().child(notice.w_full());
        if let TranslationIssue::Request { remaining, .. } = issue {
            let remaining = remaining.clone();
            row = row.child(div().child(
                kit_button("paradox-translation-retry", ButtonKind::Secondary)
                    .tab_stop(true)
                    .label(pick(self.lang, "重试翻译", "Retry translation"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.translate_paradox_segments(remaining.clone(), cx);
                    })),
            ));
        }
        Some(row)
    }
}

fn markdown_segments(source: &str) -> Vec<String> {
    let Ok(Node::Root(root)) = markdown::to_mdast(source, &markdown::ParseOptions::gfm()) else {
        return Vec::new();
    };
    root.children
        .iter()
        .flat_map(|node| {
            let mut text = String::new();
            collect_prose(node, &mut text);
            text.split("\n\n")
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn collect_prose(node: &Node, text: &mut String) {
    match node {
        Node::Text(value) => text.push_str(&value.value),
        Node::Break(_) => text.push('\n'),
        Node::Link(link) if node.to_string() == link.url => {}
        Node::Html(html) => {
            let dom =
                html5ever::parse_document(RcDom::default(), Default::default()).one(&*html.value);
            collect_html_prose(&dom.document, text);
        }
        _ => {
            if let Some(children) = node.children() {
                for child in children {
                    collect_prose(child, text);
                }
            }
            if matches!(node, Node::Paragraph(_) | Node::TableCell(_)) {
                text.push('\n');
            }
        }
    }
}

fn collect_html_prose(node: &Handle, text: &mut String) {
    let tag = match &node.data {
        NodeData::Text { contents } => {
            text.push_str(&contents.borrow());
            return;
        }
        NodeData::Element { name, .. } => name.local.as_ref(),
        _ => "",
    };
    match tag {
        "head" | "script" | "style" | "template" | "pre" | "code" | "svg" => return,
        "br" => text.push('\n'),
        _ => {
            for child in node.children.borrow().iter() {
                collect_html_prose(child, text);
            }
            match tag {
                "li" | "td" | "th" => text.push('\n'),
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" => {
                    text.push_str("\n\n");
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{markdown_segments, AppSettings, TranslationIssue};

    #[test]
    fn translation_checks_the_provider_before_sending_any_segments() {
        let mut settings = AppSettings { translation_engine: "off".into(), ..Default::default() };
        assert!(matches!(TranslationIssue::for_settings(&settings), Some(TranslationIssue::Off)));
        settings.translation_engine = "openai".into();
        assert!(matches!(TranslationIssue::for_settings(&settings), Some(TranslationIssue::Configuration(_))));
        settings.translation_engine = "google_free".into();
        assert!(TranslationIssue::for_settings(&settings).is_none());
    }

    #[test]
    fn markdown_translation_uses_prose_without_media_urls_or_code() {
        assert_eq!(markdown_segments(
            "# A mod\n\nSee [the guide](https://example.com). ![Logo](cover.png)\n\n<https://example.org>\n\n- One\n- Two\n\n\x60\x60\x60\nsecret()\n\x60\x60\x60"
        ), ["A mod", "See the guide.", "One\nTwo"]);
    }

    #[test]
    fn paradox_html_description_retains_paragraphs_and_link_labels() {
        assert_eq!(markdown_segments(
            "<p>Dark Ages &amp; Dragons.</p><p></p><p>See <a href='https://example.com'>the guide</a>.</p><img src='cover.png'><script>ignore()</script>"
        ), ["Dark Ages & Dragons.", "See the guide."]);
    }
}
