// SPDX-License-Identifier: Apache-2.0
use std::os::unix::fs::PermissionsExt as _;

use omlx_config::Settings;
use omlx_config::pyjson::Value;
use omlx_config::store::{self, quarantine_name};

#[test]
fn quarantine_names_use_utc_calendar() {
    assert_eq!(quarantine_name(0), "settings.json.corrupt-19700101-000000");
    assert_eq!(
        quarantine_name(951_782_400),
        "settings.json.corrupt-20000229-000000"
    );
    assert_eq!(
        quarantine_name(1_700_000_000),
        "settings.json.corrupt-20231114-221320"
    );
    assert_eq!(
        quarantine_name(4_102_444_799),
        "settings.json.corrupt-20991231-235959"
    );
}

#[test]
fn save_writes_mode_0600_and_leaves_no_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    Settings::default().save(&base).unwrap();
    let mode = std::fs::metadata(base.join("settings.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let mut names: Vec<String> = std::fs::read_dir(&base)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["cache", "logs", "models", "settings.json"]);
}

#[test]
fn failed_write_removes_temp_file_and_keeps_old_document() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("settings.json");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), "x").unwrap();
    assert!(store::save_setting(tmp.path(), "ui", "language", Value::Str("de".into())).is_err());
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["settings.json"]);
}

#[test]
fn corrupt_file_is_renamed_and_defaults_are_used() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("settings.json"), "{not json").unwrap();
    let settings = store::load(tmp.path()).unwrap();
    assert_eq!(settings, Settings::default());
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with("settings.json.corrupt-"), "{names:?}");
    assert_eq!(
        names[0].len(),
        "settings.json.corrupt-YYYYmmdd-HHMMSS".len()
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(&names[0])).unwrap(),
        "{not json"
    );
}
