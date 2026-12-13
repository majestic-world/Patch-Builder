use std::process::Command;

use super::*;
use crate::{build, scan};

fn build_tree(source: &Path, tree: &Path) {
    let plan = scan::run(source, tree, manifest::HashAlgorithm::Blake3, &|_, _| {}).unwrap();
    build::run(&plan, &|_, _| {}).unwrap();
}

#[test]
fn rejects_missing_and_escaping_archives_before_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(dir.path().join("outside.zip"), b"private").unwrap();
    for name in [
        "missing",
        "../outside",
        "C:/outside",
        "a\\b",
        "/outside",
        "a/./b",
    ] {
        let entry = manifest::Entry {
            path: name.into(),
            size: 1,
            hash: "0".repeat(64),
            crc32: None,
        };
        let manifest = manifest::Manifest {
            version: 1,
            hash_algorithm: manifest::HashAlgorithm::Blake3,
            files: vec![entry],
        };
        manifest::write(&tree, &manifest).unwrap();
        assert!(matches!(inventory(&tree), Err(Error::Failed(message)) if message.contains(name)));
    }
}

const CONTAINER: &str = "patch-builder-deploy";

fn docker(args: &[&str]) -> Vec<u8> {
    let result = Command::new("docker").args(args).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

fn server(script: &str, root: &str) -> Vec<u8> {
    docker(&["exec", CONTAINER, "sh", "-ec", script, "sh", root])
}

#[test]
#[ignore = "Start the disposable SSH server as described in DEPLOY.md"]
fn linux_incremental_deploy() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let tree = dir.path().join("update");
    fs::create_dir_all(source.join("System")).unwrap();
    fs::write(source.join("System/a.dat"), b"example").unwrap();
    fs::write(source.join("untouched"), b"stay").unwrap();
    build_tree(&source, &tree);
    let folder = format!(
        "/tmp/{} 'test' $x",
        dir.path().file_name().unwrap().to_string_lossy()
    );
    let mut profile = Profile {
        host: "127.0.0.1".into(),
        port: 2222,
        user: "deploy".into(),
        destination: folder.clone(),
        password: "patch-test".into(),
        ..Profile::default()
    };
    let deploy = |profile: &Profile| run(&tree, profile, &|_, _| {});
    let Error::Trust(fingerprint) = deploy(&profile).unwrap_err() else {
        panic!("expected host verification")
    };
    let host_key = server("ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub", &folder);
    assert_eq!(
        fingerprint,
        String::from_utf8(host_key)
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
    );
    profile.fingerprint = "wrong".into();
    assert!(
        deploy(&profile)
            .unwrap_err()
            .to_string()
            .contains("host key changed")
    );
    profile.fingerprint = fingerprint;
    let first = deploy(&profile).unwrap();
    assert_eq!((first.sent, first.reused), (3, 0));
    let remote = |script| server(script, &folder);
    let stamps =
        || remote(r#"cd "$1"; stat -c '%i %y' manifest.json System/a.dat.zip untouched.zip"#);
    let original = stamps();
    let repeat = deploy(&profile).unwrap();
    assert_eq!((repeat.sent, repeat.bytes, repeat.reused), (0, 0, 3));
    assert_eq!(stamps(), original);

    // Neither the manifest nor the file length reveals this corruption.
    remote(r#"cd "$1"; printf XX | dd of=System/a.dat.zip conv=notrunc 2>/dev/null"#);
    let repair = deploy(&profile).unwrap();
    let archive = fs::read(tree.join("System/a.dat.zip")).unwrap();
    assert_eq!((repair.sent, repair.bytes), (1, archive.len() as u64));
    assert_eq!(remote(r#"cat "$1/System/a.dat.zip""#), archive);
    remote(r#"rm "$1/System/a.dat.zip""#);
    assert_eq!(deploy(&profile).unwrap().sent, 1);

    // A new version alone must not overwrite an unchanged ZIP or delete remote extras.
    fs::remove_file(source.join("untouched")).unwrap();
    build_tree(&source, &tree);
    assert_eq!(deploy(&profile).unwrap().sent, 1);
    remote(r#"test -f "$1/untouched.zip""#);
    fs::write(source.join("System/a.dat"), b"changed").unwrap();
    let mut state = 1u32;
    let large: Vec<_> = (0..600_000)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8
        })
        .collect();
    fs::write(source.join("ação 'novo'"), large).unwrap();
    build_tree(&source, &tree);
    assert_eq!(deploy(&profile).unwrap().sent, 3);
    assert_eq!(
        remote(r#"cat "$1/manifest.json""#),
        fs::read(tree.join("manifest.json")).unwrap()
    );
    assert_eq!(
        remote(r#"cat "$1/ação 'novo'.zip""#),
        fs::read(tree.join("ação 'novo'.zip")).unwrap()
    );
    remote(r#"printf invalid > "$1/manifest.json""#);
    assert_eq!(deploy(&profile).unwrap().sent, 1);
    remote(r#"cd "$1"; mv System backup; ln -s backup System"#);
    assert!(
        deploy(&profile)
            .unwrap_err()
            .to_string()
            .contains("symbolic link")
    );
    remote(r#"cd "$1"; unlink System; mv backup System"#);

    let key = dir.path().join("test_key");
    docker(&[
        "cp",
        "patch-builder-deploy:/root/test_key",
        key.to_str().unwrap(),
    ]);
    profile.key_path = key.to_string_lossy().into_owned();
    profile.passphrase = "patch-key".into();
    profile.password.clear();
    assert_eq!(deploy(&profile).unwrap().sent, 0);
    profile.user = "both".into();
    assert!(
        deploy(&profile)
            .unwrap_err()
            .to_string()
            .contains("password")
    );
    profile.password = "patch-test".into();
    assert_eq!(deploy(&profile).unwrap().sent, 0);
    remote(r#"rm -rf -- "$1""#);
}
