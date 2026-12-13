use std::f32::consts::TAU;

use gpui::{
    Div, FontWeight, PathBuilder, Pixels, Rgba, Role, Stateful, canvas, div, point, prelude::*, px,
};

use super::layout::icon;
use super::theme::Theme;
use crate::format;
use crate::session::{Activity, Impact};

pub(super) fn build_plan(
    impact: &Impact,
    activity: Activity,
    window_height: Pixels,
    theme: Theme,
) -> Stateful<Div> {
    let status = match (&impact.publication, impact.before) {
        _ if activity == Activity::Building => "Building",
        (Some(result), _) if result.manifest_written => "Published",
        (Some(_), _) => "Manifest kept",
        (None, None) => "First build",
        (None, Some(before)) if before != impact.after => "Update ready",
        (None, _) if impact.has_work => "Archive repair",
        (None, _) => "Up to date",
    };
    let version = match impact.before {
        Some(before) if before != impact.after => format!("v{before} → v{}", impact.after),
        _ => format!("v{}", impact.after),
    };
    let outcome = format!("{status}: Manifest {version}");
    let summary = &impact.summary;
    // After publication the session marks every archive as available. The report
    // still tells us how many were actually written in that build.
    let (zipped, reused, removed) = match &impact.publication {
        Some(result) => (
            result.rezipped,
            summary.manifest_files - result.rezipped,
            result.removed,
        ),
        None => (
            summary.rezip_files,
            summary.reused_archives,
            impact.to_remove,
        ),
    };
    let published = impact.publication.is_some();
    let mut details = div()
        .id("plan-details")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(20.))
        .text_size(px(13.))
        .child(
            div()
                .py(px(16.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(div().flex_none().text_color(theme.muted).child("Manifest"))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(version),
                ),
        );
    if summary.manifest_files > 0 && window_height >= px(700.) {
        let diameter = (window_height - px(600.)).min(px(144.));
        details = details.child(reuse_chart(reused, summary.manifest_files, diameter, theme));
    }
    details = details
        .child(
            div()
                .flex()
                .items_center()
                .py(px(16.))
                .border_b_1()
                .border_color(theme.border)
                .child(metric(
                    "Source files",
                    format::count(summary.manifest_files),
                    theme,
                ))
                .child(div().w(px(1.)).h(px(36.)).bg(theme.border).mr(px(20.)))
                .child(metric(
                    "Source size",
                    format::bytes(summary.manifest_bytes),
                    theme,
                )),
        )
        .child(
            div()
                .py(px(10.))
                .child(archive_row(
                    "icons/zip.svg",
                    if published { "Re-zipped" } else { "To re-zip" },
                    zipped,
                    (!published).then_some(summary.rezip_bytes),
                    theme.highlight,
                    theme,
                ))
                .child(archive_row(
                    "icons/reuse.svg",
                    if published { "Reused" } else { "To reuse" },
                    reused,
                    None,
                    theme.new,
                    theme,
                ))
                .child(archive_row(
                    "icons/trash.svg",
                    if published { "Removed" } else { "To remove" },
                    removed,
                    None,
                    theme.danger,
                    theme,
                )),
        );

    let ink = if impact.has_work {
        theme.highlight
    } else {
        theme.new
    };
    div()
        .id("build-plan")
        .role(Role::Region)
        .aria_label("Build plan")
        .flex_none()
        .w(px(316.))
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(theme.border)
        .bg(theme.raised)
        .child(
            div()
                .h(px(58.))
                .flex_none()
                .px(px(20.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(theme.border)
                .child(icon("icons/package.svg", theme.muted, 19.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Build plan"),
                )
                .child(
                    div()
                        .id("manifest-outcome")
                        .role(Role::Status)
                        .aria_label(outcome)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(9.))
                        .py(px(4.))
                        .rounded_full()
                        .bg(ink.opacity(0.11))
                        .text_color(ink)
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .when(!impact.has_work, |badge| {
                            badge.child(icon("icons/check.svg", ink, 13.))
                        })
                        .child(status),
                ),
        )
        .child(details)
        .child(
            div()
                .flex_none()
                .h(px(36.))
                .px(px(20.))
                .flex()
                .items_center()
                .gap(px(7.))
                .border_t_1()
                .border_color(theme.border)
                .text_size(px(12.))
                .text_color(theme.muted)
                .child(icon("icons/info.svg", theme.muted, 14.))
                .child("Sizes shown before compression."),
        )
}

fn metric(label: &'static str, value: String, theme: Theme) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::ListItem)
        .aria_label(format!("{label}: {value}"))
        .flex_1()
        .min_w_0()
        .child(div().text_color(theme.muted).child(label))
        .child(
            div()
                .mt(px(3.))
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
}

fn archive_row(
    glyph: &'static str,
    label: &'static str,
    count: u64,
    bytes: Option<u64>,
    ink: Rgba,
    theme: Theme,
) -> Stateful<Div> {
    let count_text = format::count(count);
    let size = bytes.map(format::bytes);
    let description = match &size {
        Some(size) => format!("{label}: {count_text} · {size}"),
        None => format!("{label}: {count_text}"),
    };
    let ink = if count == 0 { theme.muted } else { ink };
    div()
        .id(label)
        .role(Role::ListItem)
        .aria_label(description)
        .h(px(42.))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(icon(glyph, ink, 17.))
        .child(div().flex_1().child(label))
        .when_some(size, |row, size| {
            row.child(div().text_color(theme.muted).child(size))
        })
        .child(
            div()
                .min_w(px(42.))
                .flex()
                .justify_end()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.))
                .text_color(ink)
                .child(count_text),
        )
}

fn reuse_chart(reused: u64, total: u64, diameter: Pixels, theme: Theme) -> Stateful<Div> {
    let share = reused as f64 / total as f64;
    let percent = match (share * 100.).round() as u64 {
        0 if reused > 0 => "<1%".to_owned(),
        100 if reused < total => ">99%".to_owned(),
        n => format!("{n}%"),
    };
    div()
        .id("archive-reuse")
        .role(Role::Group)
        .aria_label(format!("{percent} reused"))
        .flex()
        .justify_center()
        .py(px(6.))
        .child(
            div()
                .relative()
                .size(diameter)
                .rounded_full()
                .bg(if reused == total {
                    theme.new
                } else {
                    theme.highlight
                })
                .when(reused > 0 && reused < total, |ring| {
                    ring.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let radius = bounds.size.width * 0.5;
                                let center = bounds.center();
                                let (sin, cos) = (TAU * share as f32).sin_cos();
                                let mut sector = PathBuilder::fill();
                                sector.move_to(center);
                                sector.line_to(center - point(px(0.), radius));
                                sector.arc_to(
                                    point(radius, radius),
                                    px(0.),
                                    share > 0.5,
                                    true,
                                    center + point(radius * sin, -radius * cos),
                                );
                                sector.close();
                                window.paint_path(
                                    sector.build().expect("valid reuse sector"),
                                    theme.new,
                                );
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .top(px(10.))
                        .left(px(10.))
                        .size(diameter - px(20.))
                        .rounded_full()
                        .bg(theme.raised)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .text_size((diameter * 0.24).min(px(30.)))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(percent),
                        )
                        .child(div().text_color(theme.muted).child("reused")),
                ),
        )
}
