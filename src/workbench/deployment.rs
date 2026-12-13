use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    Context, Div, Entity, FocusHandle, FontWeight, Role, Task, Window, div, prelude::*, px,
    relative, rgba,
};
use rfd::AsyncFileDialog;

use super::field::Field;
use super::theme::Theme;
use super::{Action, Done, Workbench};
use crate::deploy::{Error, Profile, Progress, Report, run};
use crate::format::{bytes, count, noun};

const HOST: usize = 0;
const PORT: usize = 1;
const DESTINATION: usize = 2;
const USER: usize = 3;
const PASSWORD: usize = 4;
const KEY: usize = 5;
const PASSPHRASE: usize = 6;
const LABELS: [&str; 7] = [
    "Server IP or hostname",
    "Port",
    "Remote folder",
    "Username",
    "Password",
    "Private key file",
    "Key passphrase",
];

pub(super) enum Dialog {
    Settings {
        fields: [Entity<Field>; LABELS.len()],
        saved: bool,
        deploy: bool,
        problem: Option<String>,
    },
    Trust(Profile),
    Running {
        address: String,
        started: Instant,
        progress: Arc<Mutex<Progress>>,
        _refresh: Task<()>,
    },
    Result {
        title: &'static str,
        detail: String,
        failed: bool,
    },
}

impl Dialog {
    pub fn available(&self, action: Action) -> bool {
        match self {
            Self::Settings { saved, .. } => {
                matches!(action, Action::Close | Action::Save | Action::Browse)
                    || (*saved && action == Action::Forget)
            }
            Self::Trust(_) => matches!(action, Action::Close | Action::Trust),
            Self::Running { .. } => false,
            Self::Result { .. } => action == Action::Close,
        }
    }
}

impl Workbench {
    pub(super) fn deploy_action(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            Action::Close => {
                self.dialog = None;
                window.focus(self.focus_for(Action::Deploy), cx);
            }
            Action::Browse => {
                let picker = AsyncFileDialog::new()
                    .set_title("Choose SSH private key")
                    .set_parent(window);
                cx.spawn_in(window, async move |view, cx| {
                    if let Some(file) = picker.pick_file().await {
                        let _ = view.update_in(cx, |view, window, cx| {
                            if let Some(Dialog::Settings { fields, .. }) = &view.dialog {
                                fields[KEY].update(cx, |field, cx| {
                                    field.set_value(file.path().to_string_lossy().into_owned(), cx);
                                    window.focus(&field.focus, cx);
                                });
                            }
                        });
                    }
                })
                .detach();
            }
            Action::Forget => match Profile::forget() {
                Ok(()) => self.deploy_action(Action::Close, window, cx),
                Err(error) => self.form_error(error.to_string()),
            },
            Action::Save => {
                let Some(Dialog::Settings { fields, deploy, .. }) = &self.dialog else {
                    return;
                };
                let deploy = *deploy;
                let value = |index: usize| fields[index].read(cx).value();
                let mut profile = Profile {
                    host: value(HOST).trim().to_owned(),
                    port: value(PORT).trim().parse().unwrap_or(0),
                    user: value(USER).trim().to_owned(),
                    destination: value(DESTINATION).trim().to_owned(),
                    password: value(PASSWORD).to_owned(),
                    key_path: value(KEY).trim().to_owned(),
                    passphrase: value(PASSPHRASE).to_owned(),
                    fingerprint: String::new(),
                };
                if let Err(message) = profile.validate() {
                    return self.form_error(message.into());
                }
                if let Ok(Some(saved)) = Profile::load()
                    && saved.host == profile.host
                    && saved.port == profile.port
                {
                    profile.fingerprint = saved.fingerprint;
                }
                if let Err(error) = profile.save() {
                    return self.form_error(format!("Could not save connection: {error}"));
                }
                if deploy {
                    self.start_deploy(profile, window, cx);
                } else {
                    self.deploy_action(Action::Close, window, cx);
                }
            }
            Action::Trust => {
                if let Some(Dialog::Trust(profile)) = self.dialog.take() {
                    if let Err(error) = profile.save() {
                        self.session.report("Host key not saved", error.to_string());
                    } else {
                        self.start_deploy(profile, window, cx);
                    }
                }
            }
            Action::Configure | Action::Deploy => {
                let deploy = action == Action::Deploy;
                let (profile, saved, problem) = match Profile::load() {
                    Ok(Some(profile)) if deploy => return self.start_deploy(profile, window, cx),
                    Ok(Some(profile)) => (profile, true, None),
                    Ok(None) => (
                        Profile {
                            port: 22,
                            ..Profile::default()
                        },
                        false,
                        None,
                    ),
                    Err(error) => (
                        Profile {
                            port: 22,
                            ..Profile::default()
                        },
                        true,
                        Some(format!(
                            "Saved connection unavailable. Re-enter it or forget it. {error}"
                        )),
                    ),
                };
                let theme = Theme::new(self.session.settings.dark_theme);
                let mut values = [
                    profile.host,
                    profile.port.to_string(),
                    profile.destination,
                    profile.user,
                    profile.password,
                    profile.key_path,
                    profile.passphrase,
                ]
                .into_iter();
                let fields: [_; LABELS.len()] = std::array::from_fn(|index| {
                    cx.new(|cx| {
                        Field::new(
                            LABELS[index],
                            values.next().unwrap(),
                            matches!(index, PASSWORD | PASSPHRASE),
                            theme,
                            cx,
                        )
                    })
                });
                let focus = fields[HOST].read(cx).focus.clone();
                window.focus(&focus, cx);
                self.dialog = Some(Dialog::Settings {
                    fields,
                    saved,
                    deploy,
                    problem,
                });
            }
            _ => unreachable!(),
        }
    }

    fn form_error(&mut self, message: String) {
        if let Some(Dialog::Settings { problem, .. }) = &mut self.dialog {
            *problem = Some(message);
        }
    }

    fn start_deploy(&mut self, profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        if self.session.settings.update_tree.is_empty() || self.session.can_build() {
            self.session.report(
                "Update tree not ready",
                "Choose a built Update tree and finish any pending Build before deploying.",
            );
            return;
        }
        let tree = PathBuf::from(self.session.settings.update_tree.as_str());
        // Sample the latest counters instead of queueing a UI event for every
        // chunk. Dropping the dialog also stops the elapsed-time refresh.
        let progress = Arc::new(Mutex::new(Progress::ReadingLocal));
        self.dialog = Some(Dialog::Running {
            address: profile.address(),
            started: Instant::now(),
            progress: progress.clone(),
            _refresh: cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    if view.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }),
        });
        window.focus(&self.root_focus, cx);
        self.launch(Some(Action::Deploy), window, cx, move |_| {
            let result = run(&tree, &profile, &|state| *progress.lock().unwrap() = state);
            Done::Deploy(Box::new(profile), result)
        });
    }

    pub(super) fn finish_deploy(
        &mut self,
        mut profile: Profile,
        result: Result<Report, Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog = Some(match result {
            Err(Error::Trust(fingerprint)) => {
                profile.fingerprint = fingerprint;
                Dialog::Trust(profile)
            }
            Err(Error::Failed(detail)) => Dialog::Result {
                title: "Deploy failed",
                detail,
                failed: true,
            },
            Ok(report) => Dialog::Result {
                title: if report.sent == 0 {
                    "Already up to date"
                } else {
                    "Deploy complete"
                },
                detail: format!(
                    "{}\n{} {} uploaded ({}) · {} unchanged",
                    profile.address(),
                    report.sent,
                    noun(report.sent, "file", "files"),
                    bytes(report.bytes),
                    report.reused
                ),
                failed: false,
            },
        });
        window.focus(self.focus_for(Action::Close), cx);
    }

    pub(super) fn move_dialog_focus(
        &self,
        dialog: &Dialog,
        backward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut order: Vec<&FocusHandle> = Vec::with_capacity(11);
        if let Dialog::Settings { fields, .. } = dialog {
            for (index, field) in fields.iter().enumerate() {
                order.push(&field.read(cx).focus);
                if index == KEY {
                    order.push(self.focus_for(Action::Browse));
                }
            }
        }
        for action in [Action::Forget, Action::Close, Action::Save, Action::Trust] {
            if dialog.available(action) {
                order.push(self.focus_for(action));
            }
        }
        if backward {
            order.reverse();
        }
        if !order.is_empty() {
            let next = order
                .iter()
                .position(|focus| focus.is_focused(window))
                .map_or(0, |i| (i + 1) % order.len());
            let focus = order[next].clone();
            window.focus(&focus, cx);
        }
    }

    pub(super) fn deploy_dialog(
        &self,
        dialog: &Dialog,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut content = div().flex().flex_col().gap(px(12.));
        let mut footer = div().flex().items_center().justify_end().gap(px(8.));
        let title = match dialog {
            Dialog::Settings {
                fields,
                saved,
                deploy,
                problem,
            } => {
                let field = |index: usize| {
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(LABELS[index]),
                        )
                        .child(fields[index].clone())
                };
                let row = || div().flex().items_end().gap(px(12.));
                content = content
                    .child(row().child(field(HOST)).child(div().w(px(96.)).child(field(PORT))))
                    .child(row().child(field(DESTINATION)))
                    .child(row().child(field(USER)).child(field(PASSWORD)))
                    .child(row().child(field(KEY)).child(self.button(Action::Browse, "Browse for a private key", theme, cx).h(px(34.)).child("Browse…")))
                    .child(row().child(field(PASSPHRASE)))
                    .child(div().text_size(px(13.)).text_color(if problem.is_some() {theme.danger} else {theme.muted})
                        .child(problem.clone().unwrap_or_else(|| "Use a password, a private key, or both. The key file stays on this computer.".into())));
                if *saved {
                    footer = footer.child(
                        self.button(
                            Action::Forget,
                            "Forget saved connection and host key",
                            theme,
                            cx,
                        )
                        .text_color(theme.danger)
                        .child("Forget connection"),
                    );
                }
                let save = if *deploy { "Save & deploy" } else { "Save" };
                footer = footer
                    .child(div().flex_1())
                    .child(
                        self.button(Action::Close, "Cancel", theme, cx)
                            .child("Cancel"),
                    )
                    .child(self.button(Action::Save, save, theme, cx).child(save));
                "Deploy to Linux"
            }
            Dialog::Trust(profile) => {
                content = content.child(profile.address()).child(div().text_color(theme.muted).child("Compare this SSH fingerprint with the server administrator’s copy before sending your credentials."))
                    .child(div().text_color(theme.highlight).child(profile.fingerprint.clone()));
                footer = footer
                    .child(
                        self.button(Action::Close, "Cancel", theme, cx)
                            .child("Cancel"),
                    )
                    .child(
                        self.button(Action::Trust, "Trust & deploy", theme, cx)
                            .child("Trust & deploy"),
                    );
                "Verify server identity"
            }
            Dialog::Running {
                address,
                started,
                progress,
                ..
            } => {
                let state = progress.lock().unwrap().clone();
                content = content
                    .child(
                        div()
                            .text_color(theme.muted)
                            .truncate()
                            .child(address.clone()),
                    )
                    .child(deploy_progress(state, started.elapsed(), theme));
                "Deploying to Linux"
            }
            Dialog::Result {
                title,
                detail,
                failed,
            } => {
                content = content.child(
                    div()
                        .text_color(if *failed { theme.danger } else { theme.text })
                        .child(detail.clone()),
                );
                footer = footer.child(
                    self.button(Action::Close, "Close", theme, cx)
                        .child("Close"),
                );
                *title
            }
        };
        let panel = div()
            .id("linux-deploy")
            .role(Role::Dialog)
            .aria_label(title)
            .w(px(560.))
            .max_h_full()
            .overflow_y_scroll()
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
                    .flex_none()
                    .text_size(px(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(content.flex_none())
            .when(!matches!(dialog, Dialog::Running { .. }), |panel| {
                panel.child(footer.flex_none())
            });
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .bg(rgba(0x10151bbb))
            .child(panel)
    }
}

fn deploy_progress(state: Progress, elapsed: Duration, theme: Theme) -> Div {
    let (stage, detail, fraction) = match state {
        Progress::ReadingLocal => ("Reading local files", None, None),
        Progress::Connecting => ("Connecting via SSH", None, None),
        Progress::ReadingRemote => ("Checking remote folders and file sizes", None, None),
        Progress::Comparing {
            algorithm,
            checked,
            total,
            hashed,
            bytes,
            waiting_for,
        } => {
            let detail = match waiting_for {
                Some(name) => format!("Waiting for server {algorithm}: {name}"),
                None => format!("Calculating local {algorithm} checksums…"),
            };
            let fraction = if bytes == 0 {
                1.
            } else {
                hashed as f64 / bytes as f64
            };
            return progress_row(
                format!(
                    "Comparing files · {} of {} checked",
                    count(checked as u64),
                    count(total as u64)
                ),
                Some(detail),
                Some(fraction),
                elapsed,
                theme,
            );
        }
        Progress::Verifying => ("Verifying the Update tree", None, None),
        Progress::Uploading { sent, total } => (
            "Uploading changes",
            Some(format!("{} of {}", bytes(sent), bytes(total))),
            (total != 0).then(|| sent as f64 / total as f64),
        ),
        Progress::Publishing => ("Finishing publication", None, None),
    };
    progress_row(stage.to_owned(), detail, fraction, elapsed, theme)
}

fn progress_row(
    stage: String,
    detail: Option<String>,
    fraction: Option<f64>,
    elapsed: Duration,
    theme: Theme,
) -> Div {
    let seconds = elapsed.as_secs();
    let clock = format!("{}:{:02}", seconds / 60, seconds % 60);
    let mut row = div()
        .id("deploy-progress")
        .role(Role::ProgressIndicator)
        .aria_label(stage.clone())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(stage))
                .when_some(fraction, |row, value| {
                    row.child(
                        div()
                            .text_color(theme.highlight)
                            .child(format!("{}%", (value * 100.).floor() as u64)),
                    )
                })
                .child(div().text_color(theme.muted).child(clock)),
        );
    if let Some(value) = fraction {
        row = row
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value(value * 100.)
            .child(
                div()
                    .h(px(6.))
                    .rounded(px(3.))
                    .bg(theme.hover)
                    .overflow_hidden()
                    .child(div().h_full().w(relative(value as f32)).bg(theme.highlight)),
            );
    }
    if let Some(text) = detail {
        row = row.aria_description(text.clone()).child(
            div()
                .truncate()
                .text_size(px(13.))
                .text_color(theme.muted)
                .child(text),
        );
    }
    div().child(row)
}
