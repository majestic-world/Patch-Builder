//! GPUI publishing workbench. The entity owns its session and receives worker events on the UI thread.

#[path = "workbench/layout.rs"]
mod layout;
#[path = "workbench/theme.rs"]
mod theme;

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;

use async_channel::Sender;
use gpui::{AppContext, Context, FocusHandle, Window};

use crate::build::{self, Report};
use crate::desktop;
use crate::error::BuildError;
use crate::gpui_session::{Activity, Impact, Session};
use crate::manifest::HashAlgorithm;
use crate::preview;
use crate::scan::{self, Plan};
use crate::settings::{self, Settings};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Source,
    UpdateTree,
    Rescan,
    Build,
    Blake3,
    Crc32,
    Appearance,
    Dismiss,
}

const ACTIONS: [Action; 8] = [
    Action::Source, Action::UpdateTree, Action::Rescan, Action::Build,
    Action::Blake3, Action::Crc32, Action::Appearance, Action::Dismiss,
];

struct Workbench {
    session: Session,
    focus: [FocusHandle; ACTIONS.len()],
    root_focus: FocusHandle,
    notice_origin: Option<FocusHandle>,
}

pub fn run(in_preview: bool) {
    gpui_platform::application().with_assets(desktop::Assets).run(move |cx| {
        desktop::initialize(cx).expect("Patch Builder fonts should load");
        cx.open_window(desktop::window_options("Patch Builder", cx), move |window, cx| {
            cx.new(|cx: &mut Context<Workbench>| {
                let settings = if in_preview {
                    Settings { source: preview::SOURCE_PATH.into(), update_tree: preview::UPDATE_TREE_PATH.into(), ..Settings::default() }
                } else {
                    settings::load()
                };
                let mut session = Session::new(settings);
                if in_preview {
                    session.activity = Activity::Preview;
                    session.impact = Some(Impact::preview(&preview::files()));
                }
                let view = Workbench {
                    session,
                    focus: ACTIONS.map(|_| cx.focus_handle()),
                    root_focus: cx.focus_handle(),
                    notice_origin: None,
                };
                window.focus(&view.root_focus, cx);
                if !in_preview {
                    cx.on_next_frame(window, |view, window, cx| view.scan(window, cx));
                }
                view
            })
        }).expect("Patch Builder window should open");
    });
}

impl Workbench {
    fn focus_for(&self, action: Action) -> &FocusHandle {
        &self.focus[action as usize]
    }

    fn available(&self, action: Action) -> bool {
        if self.session.notice().is_some() {
            return action == Action::Dismiss;
        }
        let idle = self.session.activity == Activity::Idle;
        let algorithm = self.session.settings.hash_algorithm;
        match action {
            Action::Source | Action::UpdateTree => idle,
            Action::Rescan => self.session.can_scan(),
            Action::Build => self.session.can_build(),
            Action::Blake3 => idle && algorithm != HashAlgorithm::Blake3,
            Action::Crc32 => idle && algorithm != HashAlgorithm::Crc32,
            Action::Appearance => true,
            Action::Dismiss => false,
        }
    }

    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if !self.available(action) {
            return;
        }
        match action {
            Action::Source | Action::UpdateTree => self.pick_folder(action, window, cx),
            Action::Rescan => self.scan(window, cx),
            Action::Build => self.build(window, cx),
            Action::Blake3 | Action::Crc32 => {
                self.session.settings.hash_algorithm = match (self.session.settings.hash_algorithm, action) {
                    (HashAlgorithm::Both, Action::Blake3) => HashAlgorithm::Crc32,
                    (HashAlgorithm::Both, Action::Crc32) => HashAlgorithm::Blake3,
                    _ => HashAlgorithm::Both,
                };
                self.session.save_settings();
                self.scan(window, cx);
            }
            Action::Appearance => {
                self.session.settings.dark_theme = !self.session.settings.dark_theme;
                self.session.save_settings();
            }
            Action::Dismiss => {
                self.session.dismiss_notice();
                if self.session.notice().is_none() {
                    let origin = self.notice_origin.take();
                    let focus = ACTIONS.iter().copied().find(|&action| {
                        self.available(action) && origin.as_ref() == Some(self.focus_for(action))
                    }).map_or(&self.root_focus, |action| self.focus_for(action));
                    window.focus(focus, cx);
                }
            }
        }
        self.refresh(window, cx);
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dismiss = self.focus_for(Action::Dismiss).clone();
        if self.session.notice().is_some() && !dismiss.is_focused(window) {
            self.notice_origin = window.focused(cx);
            window.focus(&dismiss, cx);
        }
        cx.notify();
    }

    fn pick_folder(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let (title, current) = if action == Action::Source {
            ("Choose the Source folder", &self.session.settings.source)
        } else {
            ("Choose the Update tree folder", &self.session.settings.update_tree)
        };
        let picker = desktop::folder_dialog(window, title, Path::new(current));
        self.session.activity = Activity::PickingFolder;
        cx.spawn_in(window, async move |view, cx| {
            let folder = picker.pick_folder().await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.session.activity = Activity::Idle;
                if let Some(folder) = folder {
                    let path = folder.path().to_string_lossy().replace('\\', "/");
                    let current = if action == Action::Source { &mut view.session.settings.source } else { &mut view.session.settings.update_tree };
                    if *current != path {
                        *current = path;
                        view.session.save_settings();
                        view.scan(window, cx);
                    }
                }
                view.refresh(window, cx);
            });
        }).detach();
    }

    fn scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((source, update_tree, algorithm)) = self.session.start_scan() {
            self.launch(window, cx, move |progress| Done::Scan(scan::run(&source, &update_tree, algorithm, progress)));
        }
    }

    fn build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(plan) = self.session.start_build() {
            self.launch(window, cx, move |progress| {
                let result = build::run(&plan, progress);
                Done::Build(plan, result)
            });
        }
    }

    fn launch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&(dyn Fn(u64, u64) + Sync)) -> Done + Send + 'static,
    ) {
        let (sender, receiver) = async_channel::unbounded();
        if let Err(error) = thread::Builder::new().spawn(move || {
            let reported = AtomicU8::new(0);
            let done = work(&|done, total| report_progress(&sender, &reported, done, total));
            let _ = sender.try_send(Event::Done(done));
        }) {
            self.session.worker_stopped();
            self.session.report("Worker not started", error.to_string());
            self.refresh(window, cx);
            return;
        }
        self.refresh(window, cx);
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(event) = receiver.recv().await {
                match event {
                    Event::Progress(percent) => {
                        if view.update(cx, |view, cx| {
                            if percent > view.session.progress {
                                view.session.progress = percent;
                                cx.notify();
                            }
                        }).is_err() { return; }
                    }
                    Event::Done(done) => {
                        let _ = view.update_in(cx, |view, window, cx| view.finish(done, window, cx));
                        return;
                    }
                }
            }
            let _ = view.update_in(cx, |view, window, cx| {
                view.session.worker_stopped();
                view.refresh(window, cx);
            });
        }).detach();
    }

    fn finish(&mut self, done: Done, window: &mut Window, cx: &mut Context<Self>) {
        match done {
            Done::Scan(result) => self.session.finish_scan(result),
            Done::Build(plan, result) => {
                if let Some(folder) = self.session.finish_build(plan, result)
                    && let Err(error) = open_folder(&folder)
                {
                    self.session.report("Update tree not opened", format!("{}: {error}", folder.display()));
                }
            }
        }
        self.refresh(window, cx);
    }
}

enum Done {
    Scan(Result<Plan, BuildError>),
    Build(Plan, Result<Report, BuildError>),
}

enum Event {
    Progress(u8),
    Done(Done),
}

fn report_progress(sender: &Sender<Event>, reported: &AtomicU8, done: u64, total: u64) {
    let percent = (u128::from(done.min(total)) * 100).checked_div(u128::from(total)).unwrap_or(100) as u8;
    if reported.fetch_max(percent, Ordering::Relaxed) < percent {
        let _ = sender.try_send(Event::Progress(percent));
    }
}

fn open_folder(folder: &Path) -> io::Result<()> {
    let native: PathBuf = folder.components().collect();
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(program).arg(native).spawn().map(drop)
}
