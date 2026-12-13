//! GPUI startup, embedded resources, and native folder selection.

use std::borrow::Cow;
use std::path::Path;

use gpui::{
    App, AssetSource, Bounds, SharedString, TitlebarOptions, Window, WindowAppearance,
    WindowBounds, WindowOptions, px, size,
};
use rfd::AsyncFileDialog;

#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync},
};

pub const UI_FONT: &str = "Inter";
pub const MONO_FONT: &str = "JetBrains Mono";

macro_rules! icons {
    ($($name:literal),+ $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../ui/icons/", $name, ".svg"))),)+
        ];
    };
}

icons!(
    "arrow-right",
    "check",
    "chevron-down",
    "chevron-right",
    "chevron-up",
    "chevrons-up-down",
    "close",
    "compare",
    "dot-grid",
    "empty-folder",
    "file",
    "folder",
    "folder-filled",
    "info",
    "logo-mark",
    "maximize",
    "minimize",
    "moon",
    "more",
    "package",
    "play",
    "refresh",
    "restore",
    "reuse",
    "sun",
    "trash",
    "zip",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect())
    }
}

pub fn initialize(cx: &mut App) -> gpui::Result<()> {
    let fonts: &[&[u8]] = &[
        include_bytes!("../ui/fonts/Inter-Regular.ttf"),
        include_bytes!("../ui/fonts/Inter-Medium.ttf"),
        include_bytes!("../ui/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../ui/fonts/Inter-Bold.ttf"),
        include_bytes!("../ui/fonts/JetBrainsMono-Regular.ttf"),
    ];
    cx.text_system()
        .add_fonts(fonts.iter().map(|data| Cow::Borrowed(*data)).collect())?;
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    Ok(())
}

pub fn window_options(title: &str, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.), px(800.)),
            cx,
        ))),
        window_min_size: Some(size(px(1040.), px(600.))),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(title.to_owned())),
            appears_transparent: cfg!(windows),
            traffic_light_position: None,
        }),
        ..Default::default()
    }
}

#[cfg(windows)]
fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

pub fn toggle_zoom(window: &Window) {
    // GPUI's Windows zoom implementation only maximizes, even on a maximized window.
    #[cfg(windows)]
    if window.is_maximized()
        && let Some(handle) = hwnd(window)
    {
        // SAFETY: GPUI owns this live HWND; no pointers outlive the call.
        unsafe { ShowWindowAsync(handle, SW_RESTORE) };
        return;
    }
    window.zoom_window();
}

pub fn set_appearance(_window: &Window, cx: &App, dark: bool) {
    cx.set_window_appearance(Some(if dark {
        WindowAppearance::Dark
    } else {
        WindowAppearance::Light
    }));
    #[cfg(windows)]
    if let Some(handle) = hwnd(_window) {
        let dark = i32::from(dark);
        // SAFETY: GPUI owns this live HWND and DWM reads a single BOOL of the supplied size.
        // Earlier Windows versions can decline the attribute; the native frame then uses the OS theme.
        unsafe {
            DwmSetWindowAttribute(
                handle,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
}

pub fn folder_dialog(window: &Window, title: &str, current: &Path) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new().set_title(title).set_parent(window);
    if current.as_os_str().is_empty() {
        dialog
    } else {
        dialog.set_directory(current)
    }
}
