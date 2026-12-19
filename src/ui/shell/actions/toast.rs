use super::super::AppView;
use super::super::shared::*;

impl AppView {

    pub(super) fn show_toast(&mut self, message: &str, tone: Tone, cx: &mut Context<Self>) {
        self.toast = Some(ToastState {
            message: message.to_string(),
            tone,
        });
        self.arm_toast(cx);
    }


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


    /// Start (or restart) the auto-dismiss timer for the current toast.
    ///
    /// The timer carries its generation, so a fast burst of toasts, a manual
    /// close or a pause can never let an older timer close a newer message.
    pub(crate) fn arm_toast(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.toast.clone() else {
            return;
        };
        self.toast_generation = self.toast_generation.wrapping_add(1);
        self.toast_paused = false;
        self.toast_armed = Some(state.message.clone());
        let generation = self.toast_generation;
        let serial = state.message.clone();
        let duration = crate::ui::shared::toast_timeout(state.tone);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_generation != generation || this.toast_paused {
                    return;
                }
                let Some(current) = this.toast.as_ref() else {
                    return;
                };
                if current.message != serial {
                    return;
                }
                this.toast = None;
                cx.notify();
            });
        })
        .detach();
    }


    /// Pause on hover/focus and restart a full countdown on leave.
    pub(crate) fn set_toast_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if paused == self.toast_paused {
            return;
        }
        self.toast_paused = paused;
        if paused {
            self.toast_generation = self.toast_generation.wrapping_add(1);
            cx.notify();
        } else if self.toast.is_some() {
            self.arm_toast(cx);
            cx.notify();
        }
    }
}
