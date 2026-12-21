use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::WindowExt as _;

use super::super::prelude::*;
use super::super::AppView;

struct AppToastNotificationId;

fn notification_type_for_tone(tone: Tone) -> NotificationType {
    match tone {
        Tone::Green => NotificationType::Success,
        Tone::Gold => NotificationType::Warning,
        Tone::Red => NotificationType::Error,
        Tone::Blue | Tone::Neutral | Tone::Accent => NotificationType::Info,
    }
}

fn notification_key(tone: Tone, message: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    hash ^= match tone {
        Tone::Green => 1,
        Tone::Gold => 2,
        Tone::Red => 3,
        Tone::Blue => 4,
        Tone::Neutral => 5,
        Tone::Accent => 6,
    };
    hash = hash.wrapping_mul(0x100000001b3);
    for byte in message.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

impl AppView {
    pub(crate) fn notify_toast(
        &mut self,
        message: impl Into<String>,
        tone: Tone,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some(ToastState {
            message: message.into(),
            tone,
        });
        self.arm_toast(cx);
        cx.notify();
    }

    /// Mark the current `self.toast` as pending delivery into the official
    /// gpui-kit `Root` notification layer on the next render frame (where
    /// `&mut Window` is available).
    pub(crate) fn arm_toast(&mut self, _cx: &mut Context<Self>) {
        if self.toast.is_none() {
            return;
        }
        self.toast_generation = self.toast_generation.wrapping_add(1);
        self.toast_paused = false;
        self.toast_armed = None;
    }

    /// Flush any pending `self.toast` into the official gpui-kit window
    /// notification layer (`WindowExt::push_notification`). Repeated identical
    /// messages reuse the same id so rapid actions replace in place.
    pub(crate) fn flush_toast_notification(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.toast.clone() else {
            return;
        };
        let stamped = format!("{}:{}", self.toast_generation, state.message);
        if self.toast_armed.as_deref() == Some(stamped.as_str()) {
            return;
        }
        self.toast_armed = Some(stamped);
        let key = notification_key(state.tone, &state.message);
        let notif_type = notification_type_for_tone(state.tone);
        let message = state.message.clone();
        window.push_notification(
            Notification::new()
                .id1::<AppToastNotificationId>(("app-toast", key))
                .with_type(notif_type)
                .message(message)
                .placement(gpui::Anchor::BottomRight)
                .autohide(true),
            cx,
        );
    }

    pub(crate) fn clear_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toast = None;
        self.toast_armed = None;
        window.clear_notifications(cx);
    }
}
