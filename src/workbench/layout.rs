use gpui::{
    AccessibleAction, Bounds, Context, Div, FontWeight, IntoElement, Render, Role, SharedString,
    Stateful, Toggled, Window, canvas, deferred, div, point, prelude::*, px, relative, rgba, size,
    svg,
};

use super::plan::build_plan;
use super::theme::Theme;
use super::titlebar::TITLE_HEIGHT;
use super::{Action, FocusNext, FocusPrevious, Folder, Workbench};
use crate::desktop::{MONO_FONT, UI_FONT};
use crate::session::Activity;

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::new(self.session.settings.dark_theme);
        div()
            .id("workbench")
            .track_focus(&self.root_focus)
            .tab_group()
            .tab_stop(false)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(UI_FONT)
            .text_size(px(14.))
            .text_color(theme.text)
            .bg(theme.canvas)
            .on_action(
                cx.listener(|view, _: &FocusNext, window, cx| view.move_focus(false, window, cx)),
            )
            .on_action(
                cx.listener(|view, _: &FocusPrevious, window, cx| {
                    view.move_focus(true, window, cx)
                }),
            )
            .capture_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if view.dialog.is_some() {
                    if event.keystroke.key == "escape" {
                        view.act(Action::Close, window, cx);
                        cx.stop_propagation();
                    }
                } else if view.menu_key(&event.keystroke.key, window, cx) {
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" && view.session.notice().is_some() {
                    view.act(Action::Dismiss, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(dot_grid(theme))
            .child(self.command_area(window, theme, cx))
            .child(
                div()
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .mx(px(24.))
                    .mb(px(24.))
                    .overflow_hidden()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel)
                    .child(self.comparison_panel(theme, cx))
                    .when_some(self.session.impact.as_ref(), |row, impact| {
                        row.child(build_plan(
                            impact,
                            self.session.activity,
                            window.viewport_size().height,
                            theme,
                        ))
                    }),
            )
            .when(self.menu.open, |root| {
                root.child(self.menu_panel(theme, cx))
            })
            .when_some(self.dialog.as_ref(), |root, dialog| {
                root.child(self.deploy_dialog(dialog, theme, cx))
            })
            .when_some(self.session.notice(), |root, notice| {
                root.child(
                    div()
                        .id("notice-scrim")
                        .absolute()
                        .inset_0()
                        .top(px(TITLE_HEIGHT))
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x10151bbb))
                        .child(
                            div()
                                .id("notice")
                                .role(Role::AlertDialog)
                                .aria_label(notice.title)
                                .aria_description(notice.detail.clone())
                                .w(px(520.))
                                .max_w_full()
                                .max_h_full()
                                .flex()
                                .flex_col()
                                .gap(px(16.))
                                .p(px(24.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(theme.control_border)
                                .bg(theme.panel)
                                .child(
                                    div()
                                        .text_size(px(19.))
                                        .text_color(theme.danger)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(notice.title),
                                )
                                .child(
                                    div()
                                        .id("notice-detail")
                                        .min_h_0()
                                        .max_h(px(260.))
                                        .overflow_y_scroll()
                                        .text_color(theme.muted)
                                        .child(notice.detail.clone()),
                                )
                                .child(
                                    div().flex().justify_end().child(
                                        self.button(Action::Dismiss, "Close error", theme, cx)
                                            .child("Close"),
                                    ),
                                ),
                        ),
                )
            })
    }
}

fn dot_grid(theme: Theme) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            // Reuse one atlas tile across window sizes instead of painting each dot.
            let tile = px(256.);
            let color = theme.dots.into();
            let mut y = bounds.top();
            while y < bounds.bottom() {
                let mut x = bounds.left();
                while x < bounds.right() {
                    if let Err(error) = window.paint_svg(
                        Bounds::new(point(x, y), size(tile, tile)),
                        "icons/dot-grid.svg".into(),
                        None,
                        Default::default(),
                        color,
                        cx,
                    ) {
                        eprintln!("Failed to paint dot grid: {error}");
                        return;
                    }
                    x += tile;
                }
                y += tile;
            }
        },
    )
    .absolute()
    .inset_0()
}

impl Workbench {
    fn move_focus(&mut self, backward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        if let Some(dialog) = &self.dialog {
            self.move_dialog_focus(dialog, backward, window, cx);
        } else if self.session.notice().is_some() {
            window.focus(self.focus_for(Action::Dismiss), cx);
        } else if backward {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    }

    fn command_area(&self, window: &Window, theme: Theme, cx: &mut Context<Self>) -> Div {
        let activity = self.session.activity;
        let dark = self.session.settings.dark_theme;
        let focused_path = window
            .last_input_was_keyboard()
            .then(|| {
                [Folder::Source, Folder::UpdateTree]
                    .into_iter()
                    .find(|folder| {
                        self.available(folder.action())
                            && self.focus_for(folder.action()).is_focused(window)
                    })
                    .map(|folder| folder.path(&self.session.settings))
                    .filter(|path| !path.is_empty())
            })
            .flatten();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(TITLE_HEIGHT))
                    .pl(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.titlebar)
                    .child(self.title_button(theme, cx))
                    .child(self.title_drag_area(theme))
                    .child(
                        self.button(
                            Action::Appearance,
                            if dark {
                                "Switch to Light theme"
                            } else {
                                "Switch to Dark theme"
                            },
                            theme,
                            cx,
                        )
                        .size(px(36.))
                        .px_0()
                        .bg(theme.titlebar)
                        .border_color(theme.titlebar)
                        .child(icon(
                            if dark {
                                "icons/sun.svg"
                            } else {
                                "icons/moon.svg"
                            },
                            theme.muted,
                            19.,
                        )),
                    )
                    .child(div().w(px(10.)))
                    .child(self.operation(
                        Action::Rescan,
                        "Rescan",
                        "icons/refresh.svg",
                        activity == Activity::Scanning,
                        theme,
                        cx,
                    ))
                    .child(div().w(px(8.)))
                    .child(self.operation(
                        Action::Build,
                        "Build",
                        "icons/play.svg",
                        activity == Activity::Building,
                        theme,
                        cx,
                    ))
                    .child(div().w(px(8.)))
                    .child(
                        self.button(Action::Deploy, "Deploy to Linux", theme, cx)
                            .h(px(34.))
                            .rounded(px(4.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Deploy"),
                    )
                    .child(div().w(px(2.)))
                    .child(
                        self.button(Action::Configure, "Linux deploy settings", theme, cx)
                            .size(px(34.))
                            .px_0()
                            .rounded(px(4.))
                            .child(icon("icons/chevron-down.svg", theme.muted, 16.)),
                    )
                    .child(div().w(px(20.)))
                    .when(cfg!(windows), |bar| {
                        bar.child(super::titlebar::controls(window, theme))
                    }),
            )
            .child(
                div()
                    .relative()
                    .mx(px(24.))
                    .my(px(20.))
                    .flex()
                    .items_end()
                    .gap(px(14.))
                    .child(self.path_field(Folder::Source, theme, cx))
                    .child(div().h(px(44.)).flex().items_center().child(icon(
                        "icons/arrow-right.svg",
                        theme.muted,
                        20.,
                    )))
                    .child(self.path_field(Folder::UpdateTree, theme, cx))
                    .when_some(focused_path, |row, path| {
                        row.child(
                            deferred(
                                div()
                                    .absolute()
                                    .top(relative(1.))
                                    .left_0()
                                    .right_0()
                                    .mt(px(4.))
                                    .child(path_tooltip(path.clone(), theme)),
                            )
                            .with_priority(1),
                        )
                    }),
            )
    }

    pub(super) fn hash_controls(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let algorithm = self.session.settings.hash_algorithm;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(13.))
            .child(div().mr(px(4.)).text_color(theme.muted).child("Hashes"))
            .child(self.hash(Action::Blake3, "BLAKE3", algorithm.blake3(), theme, cx))
            .child(self.hash(Action::Crc32, "CRC32", algorithm.crc32(), theme, cx))
    }

    fn path_field(&self, folder: Folder, theme: Theme, cx: &mut Context<Self>) -> Div {
        let path = folder.path(&self.session.settings);
        div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.))
                    .child(folder.label()),
            )
            .child(
                self.button(folder.action(), folder.picker_title(), theme, cx)
                    .h(px(44.))
                    .gap(px(10.))
                    .px(px(14.))
                    .bg(theme.panel)
                    .border_color(theme.border)
                    .justify_start()
                    .aria_description(path.clone())
                    .when(!path.is_empty(), |button| {
                        button.tooltip({
                            let path = path.clone();
                            move |_, cx| cx.new(|_| PathTooltip(path.clone(), theme)).into()
                        })
                    })
                    .child(icon("icons/folder.svg", theme.muted, 18.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_ellipsis_middle()
                            .when(!path.is_empty(), |text| text.font_family(MONO_FONT))
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(13.))
                            .text_color(if path.is_empty() {
                                theme.muted
                            } else {
                                theme.text
                            })
                            .child(if path.is_empty() {
                                "Choose a folder…".into()
                            } else {
                                path.clone()
                            }),
                    )
                    .child(icon("icons/more.svg", theme.muted, 18.)),
            )
    }

    fn hash(
        &self,
        action: Action,
        label: &'static str,
        checked: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.button(action, label, theme, cx)
            .h(px(32.))
            .px(px(8.))
            .gap(px(8.))
            .bg(theme.panel)
            .border_color(theme.panel)
            .text_color(if checked { theme.text } else { theme.muted })
            .role(Role::CheckBox)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme.disabled)
                    .when(checked, |mark| {
                        mark.bg(theme.accent)
                            .border_color(theme.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icons/check.svg", theme.accent_ink, 12.))
                    }),
            )
            .child(label)
    }

    fn operation(
        &self,
        action: Action,
        label: &'static str,
        glyph: &'static str,
        running: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let percent = self.session.progress;
        let ink = if !self.available(action) {
            theme.disabled
        } else if self.primary(action) {
            theme.accent_ink
        } else {
            theme.text
        };
        let label: SharedString = if running {
            format!(
                "{}… {percent}%",
                if action == Action::Build {
                    "Building"
                } else {
                    "Scanning"
                }
            )
            .into()
        } else {
            label.into()
        };
        self.button(action, label.clone(), theme, cx)
            .w(px(if running { 148. } else { 104. }))
            .h(px(34.))
            .rounded(px(4.))
            .font_weight(FontWeight::SEMIBOLD)
            .flex_none()
            .relative()
            .overflow_hidden()
            .when(running, |button| {
                button
                    .text_color(theme.text)
                    .role(Role::ProgressIndicator)
                    .aria_label(label.clone())
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(100.)
                    .aria_numeric_value(f64::from(percent))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(gpui::relative(f32::from(percent) / 100.))
                            .bg(theme.selected),
                    )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(!running, |content| content.child(icon(glyph, ink, 16.)))
                    .child(label),
            )
    }

    fn primary(&self, action: Action) -> bool {
        match action {
            Action::Build | Action::Dismiss | Action::Save | Action::Trust => true,
            Action::Rescan => !self.session.can_build(),
            _ => false,
        }
    }

    pub(super) fn button(
        &self,
        action: Action,
        label: impl Into<SharedString>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = match action {
            Action::Source => "source",
            Action::UpdateTree => "update-tree",
            Action::Rescan => "rescan",
            Action::Build => "build",
            Action::Blake3 => "blake3",
            Action::Crc32 => "crc32",
            Action::Appearance => "appearance",
            Action::Sort => "sort",
            Action::Dismiss => "dismiss-notice",
            Action::Menu => "app-menu",
            Action::Exit => "exit",
            Action::Deploy => "deploy",
            Action::Configure => "deploy-settings",
            Action::Save => "deploy-save",
            Action::Browse => "deploy-browse",
            Action::Close => "deploy-close",
            Action::Trust => "deploy-trust",
            Action::Forget => "deploy-forget",
        };
        let label = label.into();
        let button = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .h(px(36.))
            .px(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.raised)
            .font_weight(FontWeight::MEDIUM);
        if !self.available(action) {
            return button
                .aria_label(format!("{label} (unavailable)"))
                .bg(theme.raised)
                .border_color(theme.border)
                .text_color(theme.disabled);
        }
        let entity = cx.weak_entity();
        let primary = self.primary(action);
        button
            .track_focus(self.focus_for(action))
            .cursor_pointer()
            .when(primary, |button| {
                button
                    .bg(theme.accent)
                    .border_color(theme.accent)
                    .text_color(theme.accent_ink)
            })
            .focus_visible(move |style| {
                style.border_color(if primary {
                    theme.accent_ink
                } else {
                    theme.accent
                })
            })
            .hover(move |style| {
                style.bg(if primary {
                    theme.accent_hover
                } else {
                    theme.hover
                })
            })
            // An open menu already closes on mouse-down outside the popup, including its trigger.
            .when(action != Action::Menu || !self.menu.open, |button| {
                button
                    .on_click(cx.listener(move |view, _, window, cx| view.act(action, window, cx)))
            })
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                let _ = entity.update(cx, |view, cx| view.act(action, window, cx));
            })
    }
}

pub(super) struct PathTooltip(pub(super) SharedString, pub(super) Theme);

impl Render for PathTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        path_tooltip(self.0.clone(), self.1).max_w(px(560.))
    }
}

fn path_tooltip(path: SharedString, theme: Theme) -> Div {
    div()
        .px(px(8.))
        .py(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme.control_border)
        .bg(theme.panel)
        .text_color(theme.text)
        .font_family(MONO_FONT)
        .text_size(px(12.))
        .child(path)
}

pub(super) fn icon(path: &'static str, color: gpui::Rgba, size: f32) -> gpui::Svg {
    svg()
        .flex_none()
        .path(path)
        .text_color(color)
        .size(px(size))
}
