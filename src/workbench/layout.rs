use gpui::{
    AccessibleAction, Context, Div, FontWeight, IntoElement, Render, Role, SharedString, Stateful,
    Toggled, Window, deferred, div, prelude::*, px, relative, rgba, svg,
};

use super::theme::Theme;
use super::{Action, FocusNext, FocusPrevious, Folder, Workbench};
use crate::desktop::{MONO_FONT, UI_FONT};
use crate::format;
use crate::session::{Activity, Impact};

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
            .gap(px(16.))
            .p(px(20.))
            .font_family(UI_FONT)
            .text_size(px(13.))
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
                if event.keystroke.key == "escape" && view.session.notice().is_some() {
                    view.act(Action::Dismiss, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.command_area(window, theme, cx))
            .child(
                div()
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .items_start()
                    .gap(px(14.))
                    .child(self.comparison_panel(theme, cx))
                    .child(build_plan(
                        self.session.impact.as_ref(),
                        self.session.activity,
                        self.session.can_scan(),
                        theme,
                    )),
            )
            .when_some(self.session.notice(), |root, notice| {
                root.child(
                    div()
                        .id("notice-scrim")
                        .absolute()
                        .inset_0()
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
                                .gap(px(14.))
                                .p(px(20.))
                                .rounded(px(9.))
                                .border_1()
                                .border_color(theme.control_border)
                                .bg(theme.panel)
                                .child(
                                    div()
                                        .text_size(px(17.))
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

impl Workbench {
    fn move_focus(&self, backward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.notice().is_some() {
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
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(icon("icons/logo-mark.svg", theme.accent, 22.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Patch Builder"),
                    )
                    .when(activity == Activity::Preview, |row| {
                        row.child(div().text_color(theme.muted).child("Preview"))
                    })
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
                        .child(icon(
                            if dark {
                                "icons/sun.svg"
                            } else {
                                "icons/moon.svg"
                            },
                            theme.muted,
                            16.,
                        )),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_end()
                    .gap(px(10.))
                    .child(self.path_field(Folder::Source, theme, cx))
                    .child(self.path_field(Folder::UpdateTree, theme, cx))
                    .child(self.operation(
                        Action::Rescan,
                        "Rescan",
                        "icons/refresh.svg",
                        activity == Activity::Scanning,
                        theme,
                        cx,
                    ))
                    .child(self.operation(
                        Action::Build,
                        "Build",
                        "icons/play.svg",
                        activity == Activity::Building,
                        theme,
                        cx,
                    ))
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
            .gap(px(7.))
            .child(div().mr(px(2.)).text_color(theme.muted).child("Hash"))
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
            .gap(px(6.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted)
                    .child(folder.label()),
            )
            .child(
                self.button(folder.action(), folder.picker_title(), theme, cx)
                    .h(px(38.))
                    .justify_start()
                    .aria_description(path.clone())
                    .when(!path.is_empty(), |button| {
                        button.tooltip({
                            let path = path.clone();
                            move |_, cx| cx.new(|_| PathTooltip(path.clone(), theme)).into()
                        })
                    })
                    .child(icon("icons/folder.svg", theme.muted, 16.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_ellipsis_middle()
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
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
                    ),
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
            .h(px(26.))
            .role(Role::CheckBox)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(checked, |button| {
                button.bg(theme.selected).text_color(theme.text)
            })
            .child(
                div()
                    .flex_none()
                    .size(px(13.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(theme.control_border)
                    .when(checked, |mark| {
                        mark.bg(theme.accent)
                            .border_color(theme.accent)
                            .text_color(theme.accent_ink)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .child("✓")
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
        let primary = action == Action::Build;
        let enabled = self.available(action);
        let label: SharedString = if running {
            format!(
                "{}… {percent}%",
                if primary { "Building" } else { "Scanning" }
            )
            .into()
        } else {
            label.into()
        };
        self.button(action, label.clone(), theme, cx)
            .w(px(118.))
            .h(px(38.))
            .flex_none()
            .relative()
            .overflow_hidden()
            .when(running, |button| {
                button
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
                    .gap(px(6.))
                    .when(!running, |content| {
                        content.child(icon(
                            glyph,
                            if primary && enabled {
                                theme.accent_ink
                            } else {
                                theme.muted
                            },
                            15.,
                        ))
                    })
                    .child(label),
            )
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
        };
        let label = label.into();
        let button = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .h(px(31.))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .rounded(px(5.))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.raised)
            .font_weight(FontWeight::MEDIUM);
        if !self.available(action) {
            return button
                .aria_label(format!("{label} (unavailable)"))
                .bg(theme.panel)
                .border_color(theme.border)
                .text_color(theme.muted);
        }
        let entity = cx.weak_entity();
        let primary = action == Action::Build;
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
            .on_click(cx.listener(move |view, _, window, cx| view.act(action, window, cx)))
            .on_key_down(
                cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        view.act(action, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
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

fn build_plan(
    impact: Option<&Impact>,
    activity: Activity,
    can_scan: bool,
    theme: Theme,
) -> Stateful<Div> {
    let panel = div()
        .id("build-plan")
        .role(Role::Region)
        .aria_label("Build plan")
        .flex_none()
        .w(px(294.))
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel)
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Build plan"),
        );
    let Some(impact) = impact else {
        let hint = if activity == Activity::Scanning {
            "The Plan will appear when Scan finishes."
        } else if can_scan {
            "Run Rescan to see what Build will publish."
        } else {
            "Choose both folders to see what Build will publish."
        };
        return panel.child(
            div()
                .id("plan-hint")
                .role(Role::Status)
                .aria_label(hint)
                .p(px(16.))
                .text_color(theme.muted)
                .child(hint),
        );
    };
    let (status, version) = match (impact.publication.as_ref(), impact.before) {
        (Some(result), _) => (
            if result.manifest_written {
                "Published"
            } else {
                "Manifest kept"
            },
            format!("Manifest v{}", impact.after),
        ),
        (None, None) => ("First publication", format!("Manifest v{}", impact.after)),
        (None, Some(before)) if before != impact.after => (
            "Next publication",
            format!("Manifest v{before} → v{}", impact.after),
        ),
        (None, Some(_)) if impact.has_work => (
            "Archive repair",
            format!("Manifest v{} stays", impact.after),
        ),
        (None, Some(_)) => (
            "Update tree is up to date",
            format!("Manifest v{}", impact.after),
        ),
    };
    let summary = &impact.summary;
    let (label, rezipped, removed) = match &impact.publication {
        Some(result) => ("Re-zipped", format::count(result.rezipped), result.removed),
        None => (
            "To re-zip",
            sized(summary.rezip_files, summary.rezip_bytes),
            impact.to_remove,
        ),
    };
    panel
        .child(
            div()
                .id("manifest-outcome")
                .role(Role::Status)
                .aria_label(format!("{status}: {version}"))
                .px(px(16.))
                .pt(px(8.))
                .pb(px(16.))
                .bg(theme.raised)
                .border_t_1()
                .border_b_1()
                .border_color(theme.border)
                .child(div().text_color(theme.muted).child(status))
                .child(
                    div()
                        .mt(px(4.))
                        .text_color(theme.accent)
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(version),
                ),
        )
        .child(
            div()
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(13.))
                .child(stat(
                    "Manifest contents",
                    sized(summary.manifest_files, summary.manifest_bytes),
                    theme.muted,
                    theme,
                ))
                .child(stat(label, rezipped, theme.muted, theme))
                .child(stat(
                    if impact.publication.is_some() {
                        "Available Archives"
                    } else {
                        "To reuse"
                    },
                    format::count(summary.reused_archives),
                    theme.new,
                    theme,
                ))
                .child(stat(
                    if impact.publication.is_some() {
                        "Removed"
                    } else {
                        "To remove"
                    },
                    format::count(removed),
                    if removed > 0 {
                        theme.danger
                    } else {
                        theme.muted
                    },
                    theme,
                ))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.muted)
                        .child("Sizes refer to Source files before compression."),
                ),
        )
}

fn sized(files: u64, bytes: u64) -> String {
    format!(
        "{} {} · {}",
        format::count(files),
        format::noun(files, "file", "files"),
        format::bytes(bytes)
    )
}

fn stat(label: &'static str, value: String, ink: gpui::Rgba, theme: Theme) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::ListItem)
        .aria_label(format!("{label}: {value}"))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(div().flex_none().text_color(ink).child(label))
        .child(
            div()
                .min_w_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(value),
        )
}
