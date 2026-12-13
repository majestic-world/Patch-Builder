//! The publishing session: chosen folders, the last Scan's Plan, and one operation at a time.

use std::collections::VecDeque;
use std::path::PathBuf;

use gpui::SharedString;

use crate::build::Report;
use crate::comparison::{ComparedFile, Summary};
use crate::error::BuildError;
use crate::manifest::HashAlgorithm;
use crate::scan::Plan;
use crate::settings::{self, Settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle,
    PickingFolder,
    Scanning,
    Building,
    Preview,
}

pub struct Notice {
    pub title: &'static str,
    pub detail: SharedString,
}

pub struct Impact {
    pub before: Option<u64>,
    pub after: u64,
    pub summary: Summary,
    pub to_remove: u64,
    pub has_work: bool,
    pub publication: Option<Publication>,
}

pub struct Publication {
    pub manifest_written: bool,
    pub rezipped: u64,
    pub removed: u64,
}

impl Impact {
    fn of(plan: &Plan) -> Self {
        Self {
            before: plan.previous.as_ref().map(|manifest| manifest.version),
            after: plan.next_version(),
            summary: Summary::of(&plan.files),
            to_remove: plan.removed.len() as u64,
            has_work: plan.has_work(),
            publication: None,
        }
    }

    pub fn preview(files: &[ComparedFile]) -> Self {
        Self {
            before: Some(12),
            after: 13,
            summary: Summary::of(files),
            to_remove: 0,
            has_work: true,
            publication: None,
        }
    }
}

pub struct Session {
    pub settings: Settings,
    pub activity: Activity,
    pub progress: u8,
    pub impact: Option<Impact>,
    plan: Option<Plan>,
    notices: VecDeque<Notice>,
}

impl Session {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            activity: Activity::Idle,
            progress: 0,
            plan: None,
            impact: None,
            notices: VecDeque::new(),
        }
    }

    pub fn can_scan(&self) -> bool {
        self.activity == Activity::Idle
            && !self.settings.source.is_empty()
            && !self.settings.update_tree.is_empty()
    }

    pub fn can_build(&self) -> bool {
        self.activity == Activity::Idle
            && self.impact.as_ref().is_some_and(|impact| impact.has_work)
    }

    pub fn start_scan(&mut self) -> Option<(PathBuf, PathBuf, HashAlgorithm)> {
        if !self.can_scan() {
            return None;
        }
        self.activity = Activity::Scanning;
        self.progress = 0;
        self.plan = None;
        self.impact = None;
        Some((
            self.settings.source.as_str().into(),
            self.settings.update_tree.as_str().into(),
            self.settings.hash_algorithm,
        ))
    }

    pub fn finish_scan(&mut self, result: Result<Plan, BuildError>) {
        self.activity = Activity::Idle;
        match result {
            Ok(plan) => self.set_plan(plan),
            Err(error) => self.report("Scan failed", error.to_string()),
        }
    }

    pub fn start_build(&mut self) -> Option<Plan> {
        if !self.can_build() {
            return None;
        }
        let plan = self.plan.take()?;
        self.activity = Activity::Building;
        self.progress = 0;
        Some(plan)
    }

    pub fn finish_build(
        &mut self,
        plan: Plan,
        result: Result<Report, BuildError>,
    ) -> Option<PathBuf> {
        self.activity = Activity::Idle;
        match result {
            Ok(report) => {
                let update_tree = plan.update_tree.clone();
                let publication = Publication {
                    manifest_written: report.manifest_written,
                    rezipped: report.rezipped,
                    removed: report.removed_archives,
                };
                let version = report.manifest.version;
                self.plan = Some(plan.into_published(report.manifest));
                let impact = self.impact.as_mut().expect("Build started from a Plan");
                impact.before = Some(version);
                impact.after = version;
                impact.summary.reused_archives = impact.summary.manifest_files;
                impact.summary.rezip_files = 0;
                impact.summary.rezip_bytes = 0;
                impact.to_remove = 0;
                impact.has_work = false;
                impact.publication = Some(publication);
                Some(update_tree)
            }
            Err(error) => {
                self.plan = Some(plan);
                self.report("Build failed", error.to_string());
                None
            }
        }
    }

    pub fn worker_stopped(&mut self) {
        let title = match self.activity {
            Activity::Scanning => "Scan failed",
            Activity::Building => "Build failed",
            Activity::Idle | Activity::PickingFolder | Activity::Preview => return,
        };
        self.activity = Activity::Idle;
        self.impact = None;
        self.report(
            title,
            "The work stopped unexpectedly. Rescan before building.",
        );
    }

    pub fn files(&self) -> Option<&[ComparedFile]> {
        self.plan.as_ref().map(|plan| plan.files.as_slice())
    }

    pub fn save_settings(&mut self) {
        if self.activity != Activity::Preview
            && let Err(error) = settings::save(&self.settings)
        {
            self.report(
                "Settings not saved",
                format!("The chosen settings will not be remembered: {error}"),
            );
        }
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notices.front()
    }

    pub fn dismiss_notice(&mut self) {
        self.notices.pop_front();
    }

    pub fn report(&mut self, title: &'static str, detail: impl Into<SharedString>) {
        self.notices.push_back(Notice {
            title,
            detail: detail.into(),
        });
    }

    fn set_plan(&mut self, plan: Plan) {
        self.impact = Some(Impact::of(&plan));
        self.plan = Some(plan);
    }
}

#[cfg(test)]
#[path = "../tests/unit/session.rs"]
mod tests;
