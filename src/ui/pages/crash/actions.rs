use super::prelude::*;
use super::helpers::*;

impl AppView {
    /// Put a path or a location on the clipboard.
    pub(super) fn copy_crash_text(&mut self, text: String, message: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notify_toast(message, Tone::Green, cx);
    }

    /// Open the mod in the library and make sure it is actually visible there.
    pub(super) fn open_crash_mod(&mut self, mod_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.mod_filter = ModFilter::All;
        self.mod_query.clear();
        self.selected_mod_id = Some(mod_id.clone());
        if let Some(row) = self
            .filtered_mods()
            .iter()
            .position(|row| row.id.eq_ignore_ascii_case(&mod_id))
        {
            self.scroll_handle.scroll_to_item(row, ScrollStrategy::Top);
        }
        self.search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.goto(Route::ModLibrary, window, cx);
    }

    pub(super) fn open_crash_mod_folder(&mut self, entry: &ModEntry, cx: &mut Context<Self>) {
        let target = entry
            .path
            .as_ref()
            .filter(|path| path.is_dir())
            .or_else(|| entry.archive_path.as_ref().filter(|path| path.exists()))
            .map(|path| path.to_path_buf());
        let Some(target) = target else {
            self.notify_toast(
                pick(self.lang, "Mod 目录不存在", "Mod folder is unavailable"),
                Tone::Gold,
                cx,
            );
            return;
        };
        if let Err(error) = open_crash_target(&target.to_string_lossy()) {
            self.notify_toast(
                format!(
                    "{} · {error}",
                    pick(self.lang, "无法打开目录", "Could not open folder")
                ),
                Tone::Red,
                cx,
            );
        }
    }

    pub(super) fn open_crash_folder(&mut self, directory: &Path, cx: &mut Context<Self>) {
        let result = if directory.is_dir() {
            open_crash_target(&directory.to_string_lossy())
        } else {
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        };
        if let Err(error) = result {
            self.notify_toast(
                format!(
                    "{} · {error}",
                    pick(self.lang, "无法打开目录", "Could not open folder")
                ),
                Tone::Red,
                cx,
            );
        }
    }
}
