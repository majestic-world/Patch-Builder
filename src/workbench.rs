//! GPUI publishing workbench. The entity owns its session and receives worker events on the UI thread.

mod deployment;
mod field;
mod files;
mod layout;
mod plan;
mod theme;
mod titlebar;

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;

use async_channel::Sender;
use gpui::{AppContext, Context, FocusHandle, KeyBinding, SharedString, Window, actions};

use self::files::Comparison;

use crate::build::{self, Report};
use crate::deploy;
use crate::desktop;
use crate::error::BuildError;
use crate::manifest::HashAlgorithm;
use crate::preview;
use crate::scan::{self, Plan};
use crate::session::{Activity, Impact, Session};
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
    Sort,
    Dismiss,
    Menu,
    Exit,
    Deploy,
    Configure,
    Save,
    Browse,
    Close,
    Trust,
    Forget,
}

#[derive(Clone, Copy)]
enum Folder {
    Source,
    UpdateTree,
}

impl Folder {
    fn action(self) -> Action {
        match self {
            Self::Source => Action::Source,
            Self::UpdateTree => Action::UpdateTree,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::UpdateTree => "Update tree",
        }
    }

    fn picker_title(self) -> &'static str {
        match self {
            Self::Source => "Choose the Source folder",
            Self::UpdateTree => "Choose the Update tree folder",
        }
    }

    fn path(self, settings: &Settings) -> &SharedString {
        match self {
            Self::Source => &settings.source,
            Self::UpdateTree => &settings.update_tree,
        }
    }

    fn set_path(self, settings: &mut Settings, path: String) {
        match self {
            Self::Source => settings.source = path.into(),
            Self::UpdateTree => settings.update_tree = path.into(),
        }
    }
}

actions!(patch_builder, [FocusNext, FocusPrevious]);

const ACTIONS: [Action; 18] = [
    Action::Source,
    Action::UpdateTree,
    Action::Rescan,
    Action::Build,
    Action::Blake3,
    Action::Crc32,
    Action::Appearance,
    Action::Sort,
    Action::Dismiss,
    Action::Menu,
    Action::Exit,
    Action::Deploy,
    Action::Configure,
    Action::Save,
    Action::Browse,
    Action::Close,
    Action::Trust,
    Action::Forget,
];

struct Workbench {
    session: Session,
    comparison: Comparison,
    focus: [FocusHandle; ACTIONS.len()],
    root_focus: FocusHandle,
    notice_origin: Option<FocusHandle>,
    menu: titlebar::Menu,
    dialog: Option<deployment::Dialog>,
}

pub fn run(in_preview: bool) {
    gpui_platform::application()
        .with_assets(desktop::Assets)
        .run(move |cx| {
            desktop::initialize(cx).expect("Patch Builder fonts should load");
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, None),
                KeyBinding::new("shift-tab", FocusPrevious, None),
            ]);
            cx.open_window(
                desktop::window_options("Patch Builder", cx),
                move |window, cx| {
                    cx.new(|cx: &mut Context<Workbench>| {
                        let settings = if in_preview {
                            Settings {
                                source: preview::SOURCE_PATH.into(),
                                update_tree: preview::UPDATE_TREE_PATH.into(),
                                ..Settings::default()
                            }
                        } else {
                            settings::load()
                        };
                        let mut session = Session::new(settings);
                        let mut comparison = Comparison::new(cx.focus_handle().tab_stop(true));
                        if in_preview {
                            let files = preview::files();
                            session.activity = Activity::Preview;
                            session.impact = Some(Impact::preview(&files));
                            comparison.show(&files, Some(preview::SELECTED_PATH));
                        }
                        let view = Workbench {
                            session,
                            comparison,
                            focus: ACTIONS.map(|_| cx.focus_handle().tab_stop(true)),
                            root_focus: cx.focus_handle(),
                            notice_origin: None,
                            menu: titlebar::Menu::new(cx),
                            dialog: None,
                        };
                        cx.observe_window_activation(window, |view, window, cx| {
                            if !window.is_window_active() {
                                view.close_menu(window, cx);
                            }
                        })
                        .detach();
                        desktop::set_appearance(window, cx, view.session.settings.dark_theme);
                        window.focus(&view.root_focus, cx);
                        if !in_preview {
                            cx.on_next_frame(window, |view, window, cx| {
                                view.scan(None, window, cx);
                                view.refresh(None, window, cx);
                            });
                        }
                        view
                    })
                },
            )
            .expect("Patch Builder window should open");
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
        if let Some(dialog) = &self.dialog {
            return dialog.available(action);
        }
        let idle = self.session.activity == Activity::Idle;
        let algorithm = self.session.settings.hash_algorithm;
        match action {
            Action::Source | Action::UpdateTree => idle,
            Action::Configure | Action::Deploy => idle,
            Action::Save | Action::Browse | Action::Close | Action::Trust | Action::Forget => false,
            Action::Rescan => self.session.can_scan(),
            Action::Build => self.session.can_build(),
            Action::Blake3 => idle && algorithm != HashAlgorithm::Blake3,
            Action::Crc32 => idle && algorithm != HashAlgorithm::Crc32,
            Action::Appearance | Action::Menu | Action::Exit => true,
            Action::Sort => self.comparison.has_rows(),
            Action::Dismiss => false,
        }
    }

    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if !self.available(action) {
            return;
        }
        if action != Action::Menu {
            self.close_menu(window, cx);
        }
        match action {
            Action::Menu => self.toggle_menu(window, cx),
            Action::Exit => window.remove_window(),
            Action::Source => self.pick_folder(Folder::Source, window, cx),
            Action::UpdateTree => self.pick_folder(Folder::UpdateTree, window, cx),
            Action::Rescan => self.scan(Some(action), window, cx),
            Action::Build => self.build(window, cx),
            Action::Deploy
            | Action::Configure
            | Action::Save
            | Action::Browse
            | Action::Close
            | Action::Trust
            | Action::Forget => self.deploy_action(action, window, cx),
            Action::Blake3 | Action::Crc32 => {
                self.session.settings.hash_algorithm =
                    match (self.session.settings.hash_algorithm, action) {
                        (HashAlgorithm::Both, Action::Blake3) => HashAlgorithm::Crc32,
                        (HashAlgorithm::Both, Action::Crc32) => HashAlgorithm::Blake3,
                        _ => HashAlgorithm::Both,
                    };
                self.session.save_settings();
                self.scan(Some(action), window, cx);
            }
            Action::Appearance => {
                self.session.settings.dark_theme = !self.session.settings.dark_theme;
                desktop::set_appearance(window, cx, self.session.settings.dark_theme);
                self.session.save_settings();
            }
            Action::Sort => self.comparison.sort(),
            Action::Dismiss => {
                self.session.dismiss_notice();
                if self.session.notice().is_none() {
                    let origin = self.notice_origin.take();
                    let focus = ACTIONS
                        .iter()
                        .copied()
                        .find(|&action| {
                            self.available(action)
                                && origin.as_ref() == Some(self.focus_for(action))
                        })
                        .map_or(&self.root_focus, |action| self.focus_for(action));
                    window.focus(focus, cx);
                }
            }
        }
        self.refresh(Some(action), window, cx);
    }

    fn refresh(&mut self, origin: Option<Action>, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.notice().is_some() {
            self.close_menu(window, cx);
            if !self.focus_for(Action::Dismiss).is_focused(window) {
                self.notice_origin = origin
                    .map(|action| self.focus_for(action).clone())
                    .or_else(|| window.focused(cx));
                window.focus(self.focus_for(Action::Dismiss), cx);
            }
        } else if ACTIONS
            .iter()
            .any(|&action| self.focus_for(action).is_focused(window) && !self.available(action))
            || self.comparison.lost_focus_target(window)
        {
            window.focus(&self.root_focus, cx);
        }
        cx.notify();
    }

    fn pick_folder(&mut self, destination: Folder, window: &mut Window, cx: &mut Context<Self>) {
        let current = destination.path(&self.session.settings);
        let picker = desktop::folder_dialog(
            window,
            destination.picker_title(),
            Path::new(current.as_str()),
        );
        self.session.activity = Activity::PickingFolder;
        cx.spawn_in(window, async move |view, cx| {
            let folder = picker.pick_folder().await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.session.activity = Activity::Idle;
                if let Some(folder) = folder {
                    let path = folder.path().to_string_lossy().replace('\\', "/");
                    if destination.path(&view.session.settings).as_str() != path {
                        destination.set_path(&mut view.session.settings, path);
                        view.session.save_settings();
                        view.scan(Some(destination.action()), window, cx);
                    }
                }
                view.refresh(Some(destination.action()), window, cx);
            });
        })
        .detach();
    }

    fn scan(&mut self, origin: Option<Action>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((source, update_tree, algorithm)) = self.session.start_scan() {
            self.comparison.clear();
            self.launch(origin, window, cx, move |progress| {
                Done::Scan(scan::run(&source, &update_tree, algorithm, progress))
            });
        }
    }

    fn build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(plan) = self.session.start_build() {
            self.launch(Some(Action::Build), window, cx, move |progress| {
                let result = build::run(&plan, progress);
                Done::Build(plan, result)
            });
        }
    }

    fn launch(
        &mut self,
        origin: Option<Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&(dyn Fn(u64, u64) + Sync)) -> Done + Send + 'static,
    ) {
        let (sender, receiver) = async_channel::unbounded();
        if let Err(error) = thread::Builder::new().spawn(move || {
            let reported = AtomicU8::new(0);
            let done = work(&|done, total| report_progress(&sender, &reported, done, total));
            let _ = sender.try_send(Event::Done(Box::new(done)));
        }) {
            self.dialog = None;
            self.session.worker_stopped();
            self.session.report("Worker not started", error.to_string());
            self.comparison.clear();
            return;
        }
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(event) = receiver.recv().await {
                match event {
                    Event::Progress(percent) => {
                        if view
                            .update(cx, |view, cx| {
                                if percent > view.session.progress {
                                    view.session.progress = percent;
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    Event::Done(done) => {
                        let _ = view.update_in(cx, |view, window, cx| {
                            view.finish(*done, origin, window, cx)
                        });
                        return;
                    }
                }
            }
            let _ = view.update_in(cx, |view, window, cx| {
                if view.dialog.take().is_some() {
                    view.session.report(
                        "Deploy failed",
                        "The deployment worker stopped unexpectedly.",
                    );
                }
                view.session.worker_stopped();
                view.comparison.clear();
                view.refresh(origin, window, cx);
            });
        })
        .detach();
    }

    fn finish(
        &mut self,
        done: Done,
        origin: Option<Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match done {
            Done::Deploy(profile, result) => self.finish_deploy(*profile, result, window, cx),
            Done::Scan(result) => {
                self.session.finish_scan(result);
                if let Some(files) = self.session.files() {
                    self.comparison.show(files, None);
                }
            }
            Done::Build(plan, result) => {
                if let Some(folder) = self.session.finish_build(plan, result) {
                    if let Some(files) = self.session.files() {
                        self.comparison.show(files, None);
                    }
                    if let Err(error) = open_folder(&folder) {
                        self.session.report(
                            "Update tree not opened",
                            format!("{}: {error}", folder.display()),
                        );
                    }
                }
            }
        }
        self.refresh(origin, window, cx);
    }
}

enum Done {
    Scan(Result<Plan, BuildError>),
    Build(Plan, Result<Report, BuildError>),
    Deploy(Box<deploy::Profile>, Result<deploy::Report, deploy::Error>),
}

enum Event {
    Progress(u8),
    Done(Box<Done>),
}

fn report_progress(sender: &Sender<Event>, reported: &AtomicU8, done: u64, total: u64) {
    let percent = (u128::from(done.min(total)) * 100)
        .checked_div(u128::from(total))
        .unwrap_or(100) as u8;
    if reported.fetch_max(percent, Ordering::Relaxed) < percent {
        let _ = sender.try_send(Event::Progress(percent));
    }
}

fn open_folder(folder: &Path) -> io::Result<()> {
    let native: PathBuf = folder.components().collect();
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(native).spawn().map(drop)
}
