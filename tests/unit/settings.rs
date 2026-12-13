use super::*;

#[test]
fn first_run_defaults_to_dark() {
    assert!(Settings::default().dark_theme);
}

#[test]
fn old_settings_default_to_blake3_and_dark() {
    let settings: Settings = serde_json::from_str(r#"{"source":"client","update_tree":"updates"}"#).unwrap();
    assert_eq!(settings.source.as_str(), "client");
    assert_eq!(settings.update_tree.as_str(), "updates");
    assert_eq!(settings.hash_algorithm, HashAlgorithm::Blake3);
    assert!(settings.dark_theme);
}

#[test]
fn appearance_round_trips_with_folders_and_hash_selection() {
    for dark_theme in [false, true] {
        for (hash_algorithm, serialized) in [
            (HashAlgorithm::Blake3, "blake3"),
            (HashAlgorithm::Crc32, "crc32"),
            (HashAlgorithm::Both, "blake3+crc32"),
        ] {
            let settings = Settings {
                source: "client".into(),
                update_tree: "updates".into(),
                hash_algorithm,
                dark_theme,
            };
            let json = serde_json::to_value(&settings).unwrap();
            assert_eq!(json["hash_algorithm"], serialized);
            assert_eq!(json["dark_theme"], dark_theme);
            assert_eq!(serde_json::from_value::<Settings>(json).unwrap(), settings);
        }
    }
}
