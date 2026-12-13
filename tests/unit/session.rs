use tempfile::tempdir;

use crate::session::{Activity, Session};
use crate::{scan, settings::Settings};

#[test]
fn a_lost_build_plan_requires_rescan() {
    let source = tempdir().unwrap();
    let update_tree = tempdir().unwrap();
    std::fs::write(source.path().join("Fonts.utx"), b"font data").unwrap();
    let mut session = Session::new(Settings {
        source: source.path().display().to_string().into(),
        update_tree: update_tree.path().display().to_string().into(),
        ..Settings::default()
    });
    let (source, update_tree, algorithm) = session.start_scan().unwrap();
    session.finish_scan(scan::run(&source, &update_tree, algorithm, &|_, _| {}));
    assert!(session.can_build());

    let _lost_plan = session.start_build().unwrap();
    session.worker_stopped();

    assert_eq!(session.activity, Activity::Idle);
    assert!(!session.can_build());
    assert_eq!(session.notice().unwrap().title, "Build failed");
    session.dismiss_notice();

    let (source, update_tree, algorithm) = session.start_scan().unwrap();
    session.finish_scan(scan::run(&source, &update_tree, algorithm, &|_, _| {}));
    assert!(session.can_build());
}
