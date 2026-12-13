use gpui::{
    AccessibleAction, Context, Div, FocusHandle, FontWeight, Role, Stateful, Window,
    WindowControlArea, div, prelude::*, px, rgb,
};

use super::layout::icon;
use super::theme::Theme;
use super::{Action, Workbench};
use crate::desktop;
use crate::session::Activity;

pub(super) const TITLE_HEIGHT: f32 = 58.;

const ITEMS: [(Action, &str, &str); 6] = [
    (Action::Source, "Choose source…", "icons/folder.svg"),
    (
        Action::UpdateTree,
        "Choose update tree…",
        "icons/folder.svg",
    ),
    (Action::Rescan, "Rescan", "icons/refresh.svg"),
    (Action::Build, "Build", "icons/play.svg"),
    (Action::Appearance, "Light theme", "icons/sun.svg"),
    (Action::Exit, "Exit", "icons/close.svg"),
];

pub(super) struct Menu {
    pub open: bool,
    focus: [FocusHandle; ITEMS.len()],
}

impl Menu {
    pub fn new(cx: &Context<Workbench>) -> Self {
        Self {
            open: false,
            focus: ITEMS.map(|_| cx.focus_handle().tab_stop(false)),
        }
    }
}

impl Workbench {
    pub(super) fn title_button(&self, theme: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let entity = cx.weak_entity();
        let toggle = if self.menu.open {
            AccessibleAction::Collapse
        } else {
            AccessibleAction::Expand
        };
        self.button(Action::Menu, "Patch Builder menu", theme, cx)
            .aria_expanded(self.menu.open)
            .on_a11y_action(toggle, move |_, window, cx| {
                let _ = entity.update(cx, |view, cx| view.act(Action::Menu, window, cx));
            })
            .h(px(40.))
            .px(px(10.))
            .gap(px(9.))
            .bg(if self.menu.open {
                theme.hover
            } else {
                theme.titlebar
            })
            .border_color(theme.titlebar)
            .text_size(px(17.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(icon("icons/logo-mark.svg", theme.highlight, 27.))
            .child("Patch Builder")
            .child(icon("icons/chevron-down.svg", theme.muted, 15.))
    }

    pub(super) fn title_drag_area(&self, theme: Theme) -> Div {
        div()
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .when(cfg!(windows), |area| {
                area.window_control_area(WindowControlArea::Drag)
            })
            .when(self.session.activity == Activity::Preview, |area| {
                area.child(
                    div()
                        .ml(px(8.))
                        .rounded(px(5.))
                        .px(px(8.))
                        .py(px(3.))
                        .text_size(px(12.))
                        .bg(theme.hover)
                        .text_color(theme.muted)
                        .child("Preview"),
                )
            })
    }

    pub(super) fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.open {
            self.close_menu(window, cx);
        } else {
            self.menu.open = true;
            self.focus_item(0, false, window, cx);
            cx.notify();
        }
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.open {
            self.menu.open = false;
            window.focus(self.focus_for(Action::Menu), cx);
            cx.notify();
        }
    }

    fn focus_item(&self, start: usize, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = ITEMS.len();
        for offset in 0..count {
            let index = (start + if reverse { count - offset } else { offset }) % count;
            if self.available(ITEMS[index].0) {
                window.focus(&self.menu.focus[index], cx);
                break;
            }
        }
    }

    pub(super) fn menu_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == "f10"
            || (!self.menu.open && key == "down" && self.focus_for(Action::Menu).is_focused(window))
        {
            self.act(Action::Menu, window, cx);
            return true;
        }
        if !self.menu.open {
            return false;
        }
        let count = ITEMS.len();
        let current = self
            .menu
            .focus
            .iter()
            .position(|item| item.is_focused(window))
            .unwrap_or(0);
        match key {
            "escape" => self.close_menu(window, cx),
            "down" => self.focus_item(current + 1, false, window, cx),
            "up" => self.focus_item(current + count - 1, true, window, cx),
            "home" => self.focus_item(0, false, window, cx),
            "end" => self.focus_item(count - 1, true, window, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn menu_panel(&self, theme: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut menu = div()
            .id("title-menu")
            .role(Role::Menu)
            .aria_label("Patch Builder")
            .absolute()
            .top(px(TITLE_HEIGHT - 4.))
            .left(px(12.))
            .w(px(252.))
            .occlude()
            .on_mouse_down_out(cx.listener(|view, _, window, cx| view.close_menu(window, cx)))
            .p(px(6.))
            .rounded(px(10.))
            .shadow_lg()
            .bg(theme.panel)
            .border_1()
            .border_color(theme.control_border);
        for (index, (action, mut label, mut glyph)) in ITEMS.into_iter().enumerate() {
            if matches!(action, Action::Rescan | Action::Appearance | Action::Exit) {
                menu = menu.child(div().mx(px(8.)).my(px(5.)).h(px(1.)).bg(theme.border));
            }
            if action == Action::Appearance && !self.session.settings.dark_theme {
                (label, glyph) = ("Dark theme", "icons/moon.svg");
            }
            let enabled = self.available(action);
            let item = div()
                .id(("menu-item", index))
                .role(Role::MenuItem)
                .aria_label(label)
                .flex()
                .items_center()
                .h(px(36.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(6.))
                .text_color(if enabled { theme.text } else { theme.disabled })
                .child(icon(
                    glyph,
                    if enabled { theme.muted } else { theme.disabled },
                    16.,
                ))
                .child(label);
            menu = menu.child(if enabled {
                let entity = cx.weak_entity();
                item.track_focus(&self.menu.focus[index])
                    .cursor_pointer()
                    .focus_visible(move |style| style.bg(theme.selected))
                    .hover(move |style| style.bg(theme.hover))
                    .on_click(cx.listener(move |view, _, window, cx| view.act(action, window, cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        let _ = entity.update(cx, |view, cx| view.act(action, window, cx));
                    })
            } else {
                item.aria_label(format!("{label} (unavailable)"))
            });
        }
        menu
    }
}

pub(super) fn controls(window: &Window, theme: Theme) -> Div {
    let (zoom, glyph) = if window.is_maximized() {
        ("Restore", "icons/restore.svg")
    } else {
        ("Maximize", "icons/maximize.svg")
    };
    div()
        .flex()
        .h_full()
        .items_center()
        .child(div().w(px(1.)).h(px(22.)).bg(theme.border))
        .child(caption(
            "Minimize",
            "icons/minimize.svg",
            WindowControlArea::Min,
            theme,
        ))
        .child(caption(zoom, glyph, WindowControlArea::Max, theme))
        .child(caption(
            "Close",
            "icons/close.svg",
            WindowControlArea::Close,
            theme,
        ))
}

fn caption(
    label: &'static str,
    glyph: &'static str,
    area: WindowControlArea,
    theme: Theme,
) -> Stateful<Div> {
    // Windows handles pointer input for these hit regions, including Snap Layouts.
    div()
        .id(label)
        .role(Role::Button)
        .aria_label(label)
        .window_control_area(area)
        .h_full()
        .w(px(46.))
        .flex()
        .items_center()
        .justify_center()
        .group(label)
        .hover(move |style| {
            style.bg(if area == WindowControlArea::Close {
                rgb(0xc42b3b)
            } else {
                theme.hover
            })
        })
        .child(
            icon(glyph, theme.text, 14.).when(area == WindowControlArea::Close, |icon| {
                icon.group_hover(label, |style| style.text_color(rgb(0xffffff)))
            }),
        )
        .on_a11y_action(AccessibleAction::Click, move |_, window, _| match area {
            WindowControlArea::Min => window.minimize_window(),
            WindowControlArea::Max => desktop::toggle_zoom(window),
            WindowControlArea::Close => window.remove_window(),
            WindowControlArea::Drag => unreachable!(),
        })
}
