use super::state::*;
use super::prelude::*;

pub(super) fn toggle_maximize(window: &Window) {
    if !window.is_maximized() {
        window.zoom_window();
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, ShowWindowAsync, SW_RESTORE,
        };
        unsafe {
            let hwnd = GetForegroundWindow();
            if !hwnd.is_null() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

/// Add `CS_DBLCLKS` to the GPUI window class so Windows turns the second
/// click on the title row into `WM_NCLBUTTONDBLCLK`; `DefWindowProc` then
/// maximises or restores the window natively. The class is registered by
/// `gpui-pre-windows` without that style, and this GPUI version exposes no
/// other way to ask for native double-click handling.
#[cfg(target_os = "windows")]
fn ensure_native_double_click() {
    use std::sync::Once;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassLongPtrW, GetClassNameW, GetWindowThreadProcessId, SetClassLongPtrW,
        CS_DBLCLKS, GCL_STYLE,
    };

    unsafe extern "system" fn add_style(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut process_id = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut process_id) };
        if process_id != std::process::id() {
            return TRUE;
        }
        let mut name = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
        if len <= 0 || String::from_utf16_lossy(&name[..len as usize]) != "Zed::Window" {
            return TRUE;
        }
        let style = unsafe { GetClassLongPtrW(hwnd, GCL_STYLE) };
        if style & CS_DBLCLKS as usize == 0 {
            unsafe {
                SetClassLongPtrW(hwnd, GCL_STYLE, (style | CS_DBLCLKS as usize) as isize);
            }
        }
        0
    }

    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        EnumWindows(Some(add_style), 0);
    });
}


pub(crate) fn open_product_window(options: Option<LaunchOptions>) {
    open_product_window_with_preview(options, None);
}

pub(crate) fn open_product_window_with_preview(
    options: Option<LaunchOptions>,
    unloaded_preview: Option<super::unloaded_preview::UnloadedPreviewConfig>,
) {
    // Overlap local preview verification with GPUI and renderer initialization.
    let (send, preview) = std::sync::mpsc::sync_channel(1);
    if options.is_none() && unloaded_preview.is_none() {
        let root = data::app_data_root(&options);
        let _ = std::thread::Builder::new().name("home-preview".into()).spawn(move || {
            let _ = send.send(super::home_preview::read(&root));
        });
    }
    application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
        init(cx);
        // Kit follows the runtime palette instead of a hard-coded dark mode,
        // so system / light / dark / custom all switch the built-in controls.
        crate::ui::palette::apply_kit_theme(cx);
        open_window(
            WindowOptions {
                // GPUI builds the first scene inside open_window. Let it do so
                // before Windows exposes the otherwise empty swap chain.
                show: !cfg!(target_os = "windows"),
                window_bounds: Some(WindowBounds::centered(
                    None,
                    size(px(1280.0), px(840.0)),
                    cx,
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some("PdxNext".into()),
                    // Draw the single 36 DIP title row ourselves so the app
                    // does not stack a system bar above it.
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(900.0), px(620.0))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                #[cfg(target_os = "windows")]
                window.defer(cx, |window, _| window.activate_window());
                cx.new(|cx| AppView::new(options.clone(), unloaded_preview, &preview, window, cx))
            },
        )
        .expect("failed to open PdxNext window");
        #[cfg(target_os = "windows")]
        ensure_native_double_click();
    });
}

