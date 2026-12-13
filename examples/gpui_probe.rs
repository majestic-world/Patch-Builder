#[path = "../src/desktop.rs"]
mod desktop;

use std::env;
use std::path::PathBuf;

use gpui::{Context, Render, Role, Window, div, prelude::*, px, rgb, svg};

struct Probe(PathBuf);

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full().flex().flex_col().items_center().justify_center().gap(px(16.))
            .bg(rgb(0x15181d)).text_color(rgb(0xedf1f5)).font_family(desktop::UI_FONT)
            .child(svg().path("icons/logo-mark.svg").size(px(36.)).text_color(rgb(0x93bdde)))
            .child("Patch Builder · GPUI desktop probe")
            .child(div().font_family(desktop::MONO_FONT).child(self.0.display().to_string()))
            .child(div().id("probe-pick").role(Role::Button).aria_label("Choose the Source folder")
                .px(px(16.)).py(px(8.)).rounded(px(5.)).bg(rgb(0x93bdde)).text_color(rgb(0x15181d))
                .on_click(cx.listener(|this, _, window, cx| {
                    let picker = desktop::folder_dialog(window, "Choose the Source folder", &this.0);
                    cx.spawn_in(window, async move |probe, cx| {
                        if let Some(folder) = picker.pick_folder().await {
                            let _ = probe.update(cx, |probe, cx| {
                                probe.0 = folder.path().to_path_buf();
                                cx.notify();
                            });
                        }
                    }).detach();
                }))
                .child("Choose the Source folder"))
    }
}

fn main() {
    gpui_platform::application().with_assets(desktop::Assets).run(|cx| {
        desktop::initialize(cx).expect("embedded fonts should load");
        cx.open_window(desktop::window_options("Patch Builder GPUI probe", cx), |_, cx| {
            cx.new(|_| Probe(env::temp_dir()))
        }).expect("the GPUI window should open");
    });
}
