use super::super::AppView;
use super::super::prelude::*;
use super::super::window::toggle_maximize;

/// The PdxNext mark, embedded so it renders identically on every install.
fn app_brand_mark() -> AnyElement {
    const BRAND: &[u8] = include_bytes!("../../../assets/pdxnext.png");
    let image = std::sync::Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        BRAND.to_vec(),
    ));
    img(image)
        .w(px(18.0))
        .h(px(18.0))
        .flex_shrink_0()
        .into_any_element()
}


impl AppView {

    /// The single 36 DIP window title row.
    ///
    /// It spans the whole window above sidebar and content: the fixed app icon
    /// plus "PdxNext" brand on the left, the native drag area in the middle and
    /// the Windows window controls on the right. Route names live only in the
    /// sidebar selection, never in this row. Every route uses the same opaque
    /// theme surface; Home artwork never paints behind this row.
    pub(super) fn render_title_row(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pinned = self.settings.window_always_on_top;
        let font = self.typography.font_family.clone();

        let control = |id: &'static str,
                       glyph: &'static str,
                       danger: bool,
                       area: Option<WindowControlArea>,
                       active: bool,
                       cx: &mut Context<Self>,
                       action: fn(&mut AppView, &mut Window, &mut Context<AppView>)|
         -> AnyElement {
            let mut button = div()
                .id(id)
                .role(gpui_kit::accesskit::Role::Button)
                .accessibility_id(format!("window.{id}"))
                .tab_index(0)
                .w(px(46.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when_some(area, |this, area| this.window_control_area(area))
                .when(active, |this| this.bg(gpui::rgb(theme::ACCENT_SOFT())))
                .hover(move |style| {
                    style.bg(if danger {
                        gpui::rgb(theme::RED())
                    } else {
                        gpui::rgb(theme::SURFACE_HI())
                    })
                })
                .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)));
            button = button.child(
                Label::new(glyph)
                    .font_family("Segoe Fluent Icons")
                    .text_color(gpui::rgb(theme::TEXT()))
                    .text_size(px(11.0)),
            );
            button.into_any_element()
        };

        let mut row = div()
            .h(px(36.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .bg(gpui::rgb(theme::TOPBAR()))
            .border_b_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .id("titlebar-brand")
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pl(px(19.0))
                    .pr(px(4.0))
                    .child(app_brand_mark())
                    .child(
                        Label::new("PdxNext")
                            .font_family(font)
                            .text_color(gpui::rgb(theme::TEXT()))
                            .text_size(px(13.0))
                            .font_semibold(),
                    ),
            );
        row = row
            .child(
                div()
                    .id("window-drag-area")
                    .flex_1()
                    .min_w(px(24.0))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(control(
                "window-pin",
                if pinned { "\u{e840}" } else { "\u{e718}" },
                false,
                None,
                pinned,
                cx,
                |this, _, cx| this.toggle_pin(cx),
            ))
            .child(control(
                "window-minimize",
                "\u{e921}",
                false,
                Some(WindowControlArea::Min),
                false,
                cx,
                |_, window, _| window.minimize_window(),
            ))
            .child(control(
                "window-maximize",
                "\u{e922}",
                false,
                Some(WindowControlArea::Max),
                false,
                cx,
                |_, window, _| toggle_maximize(window),
            ))
            .child(control(
                "window-close",
                "\u{e8bb}",
                true,
                Some(WindowControlArea::Close),
                false,
                cx,
                |_, window, _| window.remove_window(),
            ));
        row.into_any_element()
    }


    /// Toggle the always-on-top preference from the title row.
    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.window_always_on_top;
        self.persist_settings(
            move |settings| settings.window_always_on_top = next,
            "已切换窗口置顶",
            "Always-on-top toggled",
            cx,
        );
    }


    /// Manual collapse/expand from the hamburger or title-row button. The choice persists
    /// and overrides the context default (Home 56 DIP, management 192 DIP).
    pub(super) fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.sidebar_collapsed == collapsed {
            return;
        }
        self.sidebar_collapsed = collapsed;
        match self
            .settings_store
            .update(move |settings| settings.sidebar_collapsed = Some(collapsed))
        {
            Ok(settings) => self.settings = settings,
            Err(error) => {
                self.toast = Some(ToastState {
                    message: error.to_string(),
                    tone: Tone::Red,
                })
            }
        }
        cx.notify();
    }
}
