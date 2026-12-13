use std::ops::Range;

use gpui::{
    Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementInputHandler,
    EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, Role, ShapedLine, TextAlign, TextRun, UTF16Selection, Window, canvas, div, fill,
    font, point, prelude::*, px, size,
};

use super::theme::Theme;
use crate::desktop::UI_FONT;

const MASK: &str = "•";

pub(super) struct Field {
    pub(super) focus: FocusHandle,
    label: &'static str,
    theme: Theme,
    secret: bool,
    value: String,
    // These are UTF-8 byte offsets in the real value, not the displayed mask.
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    dragging: bool,
    line: Option<ShapedLine>,
    left: Pixels,
    scroll: Pixels,
}

fn line_break(ch: char) -> bool {
    matches!(ch, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

// Native text services use UTF-16. Round a position inside a surrogate pair
// up to its end, and clamp requests extending past the text.
fn bytes(text: &str, range: Range<usize>) -> Range<usize> {
    let mut chars = text.chars();
    let mut units = 0;
    let mut offset = |target| {
        while units < target {
            let Some(ch) = chars.next() else { break };
            units += ch.len_utf16();
        }
        text.len() - chars.as_str().len()
    };
    offset(range.start)..offset(range.end)
}

fn utf16(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].encode_utf16().count();
    start..start + text[range].encode_utf16().count()
}

impl Field {
    pub(super) fn new(
        label: &'static str,
        mut value: String,
        secret: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        value.retain(|ch| !line_break(ch));
        Self {
            focus: cx.focus_handle().tab_stop(true),
            label,
            theme,
            secret,
            anchor: value.len(),
            caret: value.len(),
            value,
            marked: None,
            dragging: false,
            line: None,
            left: px(0.),
            scroll: px(0.),
        }
    }

    pub(super) fn value(&self) -> &str {
        &self.value
    }

    pub(super) fn set_value(&mut self, mut value: String, cx: &mut Context<Self>) {
        value.retain(|ch| !line_break(ch));
        self.anchor = value.len();
        self.caret = value.len();
        self.value = value;
        self.marked = None;
        self.line = None;
        self.dragging = false;
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn select(&mut self, anchor: usize, caret: usize, window: &Window, cx: &mut Context<Self>) {
        self.anchor = anchor;
        self.caret = caret;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn step(&self, back: bool, word: bool) -> usize {
        let separator = |ch: char| !ch.is_alphanumeric() && ch != '_';
        if word && self.secret {
            return if back { 0 } else { self.value.len() };
        }
        if back {
            let s = &self.value[..self.caret];
            if word {
                s.trim_end_matches(separator)
                    .trim_end_matches(|c| !separator(c))
                    .len()
            } else {
                s.char_indices().next_back().map_or(0, |(i, _)| i)
            }
        } else {
            let s = &self.value[self.caret..];
            if word {
                self.value.len()
                    - s.trim_start_matches(|c| !separator(c))
                        .trim_start_matches(separator)
                        .len()
            } else {
                self.caret + s.chars().next().map_or(0, char::len_utf8)
            }
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let shortcut = mods.secondary(cx);
        // Leave AltGr and ordinary character input to the platform input handler.
        if mods.alt || (mods.platform && !shortcut) {
            return;
        }
        let (key, shortcut) = match (event.keystroke.key.as_str(), mods.shift) {
            ("insert", true) => ("v", true),
            ("delete", true) if !shortcut => ("x", true),
            (key, _) => (key, shortcut),
        };
        let range = self.selection();
        match key {
            "a" if shortcut => self.select(0, self.value.len(), window, cx),
            "v" if shortcut => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.paste(item, window, cx);
                }
            }
            "c" | "x" | "insert" if shortcut => {
                if !self.secret && !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.value[range].to_owned()));
                    if key == "x" {
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
            }
            "backspace" | "delete" => {
                if range.is_empty() {
                    self.anchor = self.step(key == "backspace", shortcut);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "left" | "right" | "home" | "end" => {
                let collapse = !mods.shift && !shortcut && !range.is_empty();
                let target = match key {
                    "home" => 0,
                    "end" => self.value.len(),
                    "left" if collapse => range.start,
                    "right" if collapse => range.end,
                    _ => self.step(key == "left", shortcut),
                };
                self.select(
                    if mods.shift { self.anchor } else { target },
                    target,
                    window,
                    cx,
                );
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn display_index(&self, offset: usize) -> usize {
        if self.secret {
            self.value[..offset].chars().count() * MASK.len()
        } else {
            offset
        }
    }

    fn index_at(&self, x: Pixels) -> Option<usize> {
        let index = self.line.as_ref()?.closest_index_for_x(x - self.left);
        Some(if self.secret {
            self.value
                .char_indices()
                .nth(index / MASK.len())
                .map_or(self.value.len(), |(i, _)| i)
        } else {
            index
        })
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.request_virtual_keyboard();
        if event.click_count > 1 {
            self.select(0, self.value.len(), window, cx);
        } else if let Some(index) = self.index_at(event.position.x) {
            self.dragging = true;
            let anchor = if event.modifiers.shift {
                self.anchor
            } else {
                index
            };
            self.select(anchor, index, window, cx);
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging
            && let Some(index) = self.index_at(event.position.x)
            && self.caret != index
        {
            self.select(self.anchor, index, window, cx);
        }
    }

    fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let range = range
            .map(|r| bytes(&self.value, r))
            .or(self.marked.take())
            .unwrap_or_else(|| self.selection());
        let cleaned;
        let text = if text.contains(line_break) {
            cleaned = text.chars().filter(|&c| !line_break(c)).collect::<String>();
            &cleaned
        } else {
            text
        };
        let inserted = range.start..range.start + text.len();
        self.value.replace_range(range, text);
        self.line = None;
        self.anchor = inserted.end;
        self.caret = inserted.end;
        inserted
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = &self.line else { return };
        let focused = self.focus.is_focused(window);
        let caret = line.x_for_index(self.display_index(self.caret));
        let width = (bounds.size.width - px(1.)).max(px(0.));
        self.scroll = if focused {
            self.scroll
                .min(caret)
                .min(line.width() - width)
                .max(caret - width)
                .max(px(0.))
        } else {
            px(0.)
        };
        self.left = bounds.left() - self.scroll;
        let origin = point(self.left, bounds.top());
        let height = bounds.size.height;
        let x = |offset| self.left + line.x_for_index(self.display_index(offset));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if focused && self.caret != self.anchor {
                let a = self.left + caret;
                let b = x(self.anchor);
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(a.min(b), bounds.top()),
                        point(a.max(b), bounds.bottom()),
                    ),
                    self.theme.selected,
                ));
            }
            if let Err(error) = line.paint(origin, height, TextAlign::Left, None, window, cx) {
                eprintln!("Failed to paint text field: {error}");
            }
            if focused {
                if let Some(marked) = &self.marked {
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            point(x(marked.start), bounds.bottom() - px(1.)),
                            point(x(marked.end), bounds.bottom()),
                        ),
                        self.theme.accent,
                    ));
                }
                window.paint_quad(fill(
                    Bounds::new(point(self.left + caret, bounds.top()), size(px(1.), height)),
                    self.theme.accent,
                ));
            }
        });
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = bytes(&self.value, range);
        let units = utf16(&self.value, bytes.clone());
        let text = if self.secret {
            MASK.repeat(units.len())
        } else {
            self.value[bytes].to_owned()
        };
        *actual = Some(units);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: utf16(&self.value, self.selection()),
            reversed: self.caret < self.anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = bytes(&self.value, range);
        self.select(range.start, range.end, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.value.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| utf16(&self.value, r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace(range, text);
        if let Some(selected) = selected {
            let selection = bytes(&self.value[inserted.clone()], selected);
            self.anchor = inserted.start + selection.start;
            self.caret = inserted.start + selection.end;
        }
        self.marked = (!inserted.is_empty()).then_some(inserted);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = bytes(&self.value, range);
        let x = |i| self.left + line.x_for_index(self.display_index(i));
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.value[..self.index_at(point.x)?].encode_utf16().count())
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let theme = self.theme;
        let line = self.line.get_or_insert_with(|| {
            let text = if self.secret {
                MASK.repeat(self.value.chars().count())
            } else {
                self.value.clone()
            };
            let run = TextRun {
                len: text.len(),
                font: font(UI_FONT),
                color: theme.text.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text.into(), px(14.), &[run], None)
        });
        div()
            .id(self.label)
            .track_focus(&self.focus)
            .role(if self.secret {
                Role::PasswordInput
            } else {
                Role::TextInput
            })
            .aria_label(self.label)
            .aria_value(line.text.clone())
            .cursor(CursorStyle::IBeam)
            .w_full()
            .min_w_0()
            .h(px(34.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(10.))
            .rounded(px(4.))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.control_border)
            .focus(move |style| style.border_color(theme.accent))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|field, _, _, _| field.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|field, _, _, _| field.dragging = false),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let focus = &entity.read(cx).focus;
                        window.handle_input(
                            focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        entity.update(cx, |field, cx| field.paint(bounds, window, cx));
                    },
                )
                .w_full()
                .h(px(20.)),
            )
    }
}
