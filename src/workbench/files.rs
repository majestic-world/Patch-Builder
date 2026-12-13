use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AccessibleAction, Context, Div, FocusHandle, FontWeight, HitboxBehavior, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role,
    ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window, canvas, div, fill,
    point, prelude::*, px, uniform_list,
};

use super::layout::{PathTooltip, icon};
use super::theme::Theme;
use super::{Action, Workbench};
use crate::comparison::{ComparedFile, FileStatus};
use crate::desktop::MONO_FONT;
use crate::format;
use crate::session::Activity;
use crate::tree::{NodeId, Row, RowKind, SortOrder, Tree};

const ROW_HEIGHT: f32 = 34.;
const STATUS_WIDTH: f32 = 120.;
const SIZE_WIDTH: f32 = 94.;
const HASH_WIDTH: f32 = 160.;

struct VisibleRow {
    node: NodeId,
    name: SharedString,
    depth: usize,
    guides: Vec<bool>,
    last: bool,
    kind: VisibleKind,
}

enum VisibleKind {
    Folder {
        expanded: bool,
    },
    File {
        status: FileStatus,
        size: SharedString,
        hash: SharedString,
    },
}

impl From<Row<'_>> for VisibleRow {
    fn from(row: Row<'_>) -> Self {
        let kind = match row.kind {
            RowKind::Folder { expanded } => VisibleKind::Folder { expanded },
            RowKind::File { status, size, hash } => VisibleKind::File {
                status,
                size: format::bytes(size).into(),
                hash: format::short_hash(hash).to_owned().into(),
            },
        };
        Self {
            node: row.node,
            name: row.name.to_owned().into(),
            depth: row.depth,
            guides: row.guides,
            last: row.is_last,
            kind,
        }
    }
}

pub(super) struct Comparison {
    tree: Option<Tree>,
    rows: Vec<VisibleRow>,
    focus: FocusHandle,
    cursor: Option<usize>,
    selected_path: Option<SharedString>,
    scroll: UniformListScrollHandle,
    thumb_grab: Rc<Cell<Option<Pixels>>>,
}

impl Comparison {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            tree: None,
            rows: Vec::new(),
            focus,
            cursor: None,
            selected_path: None,
            scroll: UniformListScrollHandle::new(),
            thumb_grab: Rc::default(),
        }
    }

    pub fn clear(&mut self) {
        self.tree = None;
        self.rows.clear();
        self.cursor = None;
        self.selected_path = None;
        self.scroll = UniformListScrollHandle::new();
        self.thumb_grab.set(None);
    }

    pub fn show(&mut self, files: &[ComparedFile], selected_path: Option<&str>) {
        self.clear();
        let mut tree = Tree::from_files(files);
        let selected = selected_path.and_then(|path| tree.find(path));
        if let Some(node) = selected {
            tree.select(node);
            self.selected_path = selected_path.map(|path| path.to_owned().into());
        }
        self.tree = Some(tree);
        self.rebuild(selected);
    }

    pub fn has_rows(&self) -> bool {
        !self.rows.is_empty()
    }

    pub fn lost_focus_target(&self, window: &Window) -> bool {
        !self.has_rows() && self.focus.is_focused(window)
    }

    pub fn sort(&mut self) {
        if let Some(tree) = &mut self.tree {
            let node = self.cursor.map(|index| self.rows[index].node);
            tree.cycle_sort();
            self.rebuild(node);
        }
    }

    fn rebuild(&mut self, cursor: Option<NodeId>) {
        self.rows.clear();
        if let Some(tree) = &self.tree {
            self.rows
                .extend(tree.rows().into_iter().map(VisibleRow::from));
        }
        self.cursor = cursor.and_then(|node| self.rows.iter().position(|row| row.node == node));
        if let Some(index) = self.cursor {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn activate(&mut self, index: usize) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let Some(tree) = &mut self.tree else { return };
        self.cursor = Some(index);
        tree.activate(row.node);
        match row.kind {
            VisibleKind::Folder { .. } => self.rebuild(Some(row.node)),
            VisibleKind::File { .. } => {
                self.selected_path = tree.relative_path(row.node).map(SharedString::from)
            }
        }
    }

    fn scrollbar(&self, theme: Theme) -> impl IntoElement + use<> {
        let scroll = self.scroll.0.borrow().base_handle.clone();
        let grab = self.thumb_grab.clone();
        // Prepaint after the list so that keyboard jumps, resizes and folded folders
        // all use this frame's scroll limits, including on the first frame.
        canvas(
            move |bounds, window, _| {
                let max = scroll.max_offset().y;
                if max <= px(0.) {
                    return None;
                }
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
                Some((scroll, max, hitbox))
            },
            move |bounds, state, window, _| {
                let Some((scroll, max, hitbox)) = state else {
                    grab.set(None);
                    return;
                };
                let track = bounds.inset(px(3.));
                let height = track.size.height;
                let fraction = bounds.size.height / (bounds.size.height + max);
                let length = (height * fraction).max(px(32.));
                let travel = height - length;
                if travel <= px(0.) {
                    return;
                }
                let mut thumb = track;
                thumb.origin.y += travel * (-scroll.offset().y / max);
                thumb.size.height = length;
                let color = if grab.get().is_some() {
                    theme.accent
                } else if hitbox.is_hovered(window) {
                    theme.muted
                } else {
                    theme.disabled
                };
                window.paint_quad(fill(bounds, theme.raised));
                window.paint_quad(fill(thumb, color).corner_radii(px(4.)));

                let seek = move |y: Pixels, anchor: Pixels| {
                    let progress = ((y - track.top() - anchor) / travel).clamp(0., 1.);
                    scroll.set_offset(point(px(0.), -max * progress));
                };
                let press = grab.clone();
                let jump = seek.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble()
                        && event.button == MouseButton::Left
                        && hitbox.is_hovered(window)
                    {
                        let y = event.position.y;
                        let anchor = if (thumb.top()..=thumb.bottom()).contains(&y) {
                            y - thumb.top()
                        } else {
                            jump(y, length * 0.5);
                            length * 0.5
                        };
                        press.set(Some(anchor));
                        window.refresh();
                        cx.stop_propagation();
                    }
                });
                // Keep dragging when the pointer leaves the narrow track.
                let drag = grab.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture()
                        && let Some(anchor) = drag.get()
                    {
                        if event.dragging() {
                            seek(event.position.y, anchor);
                            cx.stop_propagation();
                        } else {
                            drag.set(None);
                        }
                        window.refresh();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
                    if phase.capture() && event.button == MouseButton::Left && grab.take().is_some()
                    {
                        window.refresh();
                    }
                });
            },
        )
        .absolute()
        .right_0()
        .top_0()
        .bottom_0()
        .w(px(14.))
    }

    fn navigate(&mut self, key: &str) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let index = self.cursor.unwrap_or(0);
        let row = &self.rows[index];
        let next = match key {
            "up" => index.saturating_sub(1),
            "down" => (index + 1).min(self.rows.len() - 1),
            "home" => 0,
            "end" => self.rows.len() - 1,
            "right" => match row.kind {
                VisibleKind::Folder { expanded: false } => {
                    self.activate(index);
                    return true;
                }
                VisibleKind::Folder { expanded: true } => index + 1,
                VisibleKind::File { .. } => index,
            },
            "left" => {
                if matches!(row.kind, VisibleKind::Folder { expanded: true }) {
                    self.activate(index);
                    return true;
                }
                self.rows[..index]
                    .iter()
                    .rposition(|parent| parent.depth < row.depth)
                    .unwrap_or(index)
            }
            "enter" | "space" => {
                self.activate(index);
                return true;
            }
            _ => return false,
        };
        self.cursor = Some(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        true
    }
}

impl Workbench {
    pub(super) fn comparison_panel(&self, theme: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let comparison = &self.comparison;
        let enabled = comparison.has_rows() && self.session.notice().is_none();
        let (sort, glyph) = match comparison
            .tree
            .as_ref()
            .map_or(SortOrder::Source, Tree::sort)
        {
            SortOrder::Source => (
                "Sort by name ascending (current order: Source)",
                "icons/chevrons-up-down.svg",
            ),
            SortOrder::Ascending => (
                "Sort by name descending (current order: ascending)",
                "icons/chevron-up.svg",
            ),
            SortOrder::Descending => (
                "Restore Source order (current order: descending)",
                "icons/chevron-down.svg",
            ),
        };
        let panel = div()
            .id("comparison")
            .role(Role::Region)
            .aria_label("Comparison")
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex_1()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(px(58.))
                    .pl(px(20.))
                    .pr(px(12.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(icon("icons/compare.svg", theme.muted, 19.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("File comparison"),
                    )
                    .child(self.hash_controls(theme, cx)),
            );
        if !comparison.has_rows() {
            let (title, hint) = match (
                self.session.activity,
                comparison.tree.is_some(),
                self.session.can_scan(),
            ) {
                (Activity::Scanning, _, _) => (
                    "Comparing files…",
                    "Checking source files against the update manifest.",
                ),
                (_, true, _) => (
                    "The source folder is empty",
                    "Check the build plan for manifest changes and archive removals.",
                ),
                (_, _, true) => (
                    "Ready to compare",
                    "Select Rescan to see which files will change in the next build.",
                ),
                _ => (
                    "Choose folders to compare",
                    "Select the source and update tree above to start scanning.",
                ),
            };
            return panel.child(
                div()
                    .id("comparison-status")
                    .role(Role::Status)
                    .aria_label(title)
                    .aria_description(hint)
                    .flex_1()
                    .pb(px(32.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(icon("icons/empty-folder.svg", theme.muted, 224.).h(px(136.)))
                    .child(
                        div()
                            .mt(px(16.))
                            .text_size(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().mt(px(6.)).text_color(theme.muted).child(hint)),
            );
        }
        panel
            .child(
                div()
                    .h(px(36.))
                    .px(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.raised)
                    .text_color(theme.muted)
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        div().min_w_0().flex_1().child(
                            self.button(Action::Sort, sort, theme, cx)
                                .h(px(25.))
                                .px(px(3.))
                                .justify_start()
                                .bg(theme.raised)
                                .border_color(theme.raised)
                                .text_size(px(13.))
                                .child("Source file")
                                .child(icon(glyph, theme.muted, 13.)),
                        ),
                    )
                    .child(column(STATUS_WIDTH).child("Status"))
                    .child(column(SIZE_WIDTH).child("Size"))
                    .child(column(HASH_WIDTH).child("Source hash")),
            )
            .child(
                div()
                    .id("source-tree")
                    .role(Role::Tree)
                    .aria_label("Source files")
                    .relative()
                    .min_h_0()
                    .min_w_0()
                    .flex_1()
                    .when(enabled, |tree| {
                        tree.track_focus(&comparison.focus)
                            .focus_visible(move |style| style.border_color(theme.accent).border_1())
                            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                                if view.comparison.navigate(event.keystroke.key.as_str()) {
                                    cx.notify();
                                    cx.stop_propagation();
                                }
                            }))
                    })
                    .child(
                        uniform_list(
                            "comparison-rows",
                            comparison.rows.len(),
                            cx.processor(move |view, range: Range<usize>, window, cx| {
                                range
                                    .map(|index| view.file_row(index, theme, enabled, window, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&comparison.scroll)
                        .size_full(),
                    )
                    .child(comparison.scrollbar(theme)),
            )
            .child(
                div()
                    .h(px(36.))
                    .flex_none()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_t_1()
                    .border_color(theme.border)
                    .text_size(px(12.))
                    .text_color(theme.muted)
                    .child(div().flex_none().child(format!(
                        "{} {}",
                        format::count(comparison.rows.len() as u64),
                        format::noun(comparison.rows.len() as u64, "row", "rows")
                    )))
                    .when_some(comparison.selected_path.clone(), |footer, path| {
                        footer.child(
                            div()
                                .min_w_0()
                                .text_ellipsis_middle()
                                .font_family(MONO_FONT)
                                .child(path),
                        )
                    }),
            )
    }

    fn file_row(
        &self,
        index: usize,
        theme: Theme,
        enabled: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let comparison = &self.comparison;
        let row = &comparison.rows[index];
        let focused =
            comparison.focus.is_focused(window) && comparison.cursor.unwrap_or(0) == index;
        let selected = comparison.tree.as_ref().and_then(Tree::selected) == Some(row.node);
        let entity = cx.weak_entity();
        let node = row.node;
        let element = div()
            .id(("source-row", node))
            .role(Role::TreeItem)
            .aria_label(row.name.clone())
            .aria_level(row.depth + 1)
            .aria_selected(selected)
            .when(focused, |row| row.aria_active_descendant())
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .border_l_2()
            .border_color(if focused { theme.accent } else { theme.panel })
            .pl(px(14.))
            .pr(px(16.))
            .when(selected || focused, |element| {
                element.bg(if selected {
                    theme.selected
                } else {
                    theme.raised
                })
            })
            .when(enabled, |item| {
                item.cursor_pointer()
                    .when(!selected, |item| {
                        item.hover(move |style| style.bg(theme.hover))
                    })
                    .on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.activate_row(index, window, cx)
                        }),
                    )
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        let _ = entity.update(cx, |view, cx| view.activate_row(index, window, cx));
                    })
            })
            .tooltip({
                let view = cx.weak_entity();
                let fallback = row.name.clone();
                move |_, cx| {
                    let path = view
                        .upgrade()
                        .and_then(|view| view.read(cx).comparison.tree.as_ref())
                        .and_then(|tree| tree.relative_path(node))
                        .map(SharedString::from)
                        .unwrap_or_else(|| fallback.clone());
                    cx.new(|_| PathTooltip(path, theme)).into()
                }
            });
        let mut name = div().min_w_0().flex_1().h_full().flex().items_center();
        let depth = row.depth.min(8);
        for guides in row.guides.iter().take(depth.saturating_sub(1)) {
            name = name.child(
                div()
                    .w(px(12.))
                    .h_full()
                    .flex_none()
                    .when(*guides, |guide| {
                        guide.border_l_1().border_color(theme.border)
                    }),
            );
        }
        if depth > 0 {
            name = name.child(
                div()
                    .w(px(12.))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w(px(8.))
                            .border_color(theme.border)
                            .border_l_1()
                            .border_b_1()
                            .h(px(ROW_HEIGHT / 2.))
                            .self_start(),
                    )
                    .when(!row.last, |guide| {
                        guide.border_l_1().border_color(theme.border)
                    }),
            );
        }
        match &row.kind {
            VisibleKind::Folder { expanded } => element.aria_expanded(*expanded).child(
                name.gap(px(6.))
                    .child(icon(
                        if *expanded {
                            "icons/chevron-down.svg"
                        } else {
                            "icons/chevron-right.svg"
                        },
                        theme.muted,
                        12.,
                    ))
                    .child(icon(
                        if *expanded {
                            "icons/folder-filled.svg"
                        } else {
                            "icons/folder.svg"
                        },
                        theme.muted,
                        15.,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .text_ellipsis()
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.name.clone()),
                    ),
            ),
            VisibleKind::File { status, size, hash } => {
                let (status, ink, dot) = match status {
                    FileStatus::New => ("New", theme.new, theme.new),
                    FileStatus::Changed => ("Changed", theme.changed, theme.changed),
                    FileStatus::Unchanged => ("Unchanged", theme.muted, theme.disabled),
                };
                element
                    .aria_description(format!("{status}; {size}; hash {hash}"))
                    .child(
                        name.gap(px(7.))
                            .child(icon("icons/file.svg", theme.muted, 16.))
                            .child(div().min_w_0().text_ellipsis().child(row.name.clone())),
                    )
                    .child(
                        column(STATUS_WIDTH)
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(ink)
                            .child(div().size(px(6.)).rounded_full().bg(dot))
                            .child(status),
                    )
                    .child(column(SIZE_WIDTH).child(size.clone()))
                    .child(
                        column(HASH_WIDTH)
                            .font_family(MONO_FONT)
                            .text_color(theme.muted)
                            .child(hash.clone()),
                    )
            }
        }
    }

    fn activate_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.notice().is_none() {
            self.comparison.activate(index);
            window.focus(&self.comparison.focus, cx);
            cx.notify();
        }
    }
}

fn column(width: f32) -> Div {
    div().w(px(width)).flex_none().text_size(px(13.))
}
