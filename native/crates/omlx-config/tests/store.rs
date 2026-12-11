// SPDX-License-Identifier: Apache-2.0
use std::os::unix::fs::PermissionsExt as _;

use omlx_config::pyjson::{Map, Value};
use omlx_config::store::{self, quarantine_name};
use omlx_config::{ConfigError, Settings};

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
fn failed_rename_removes_written_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("settings.json");
    // A non-empty directory at the target: the temp file is created, written and
    // fsynced successfully, then the final rename onto the directory fails.
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), "x").unwrap();
    let document = Value::Dict(Map::new());
    assert!(store::write_document(tmp.path(), &document).is_err());
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["settings.json"]);
    assert_eq!(std::fs::read_to_string(target.join("keep")).unwrap(), "x");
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

fn dir_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn python_valid_but_unrepresentable_documents_are_fatal_and_left_in_place() {
    let deep = format!("{{\"x\":{}{}}}", "[".repeat(600), "]".repeat(600));
    let cases: [(&str, String, &str, usize); 4] = [
        (
            "lone high surrogate",
            r#"{"auth":{"api_key":"abcd"},"ui":{"language":"\ud800"}}"#.to_string(),
            "lone surrogate escape",
            r#"{"auth":{"api_key":"abcd"},"ui":{"language":"\ud800"#.len(),
        ),
        (
            "lone low surrogate",
            r#"{"a":"\udc00x"}"#.to_string(),
            "lone surrogate escape",
            r#"{"a":"\udc00"#.len(),
        ),
        (
            "integer beyond i128",
            r#"{"x":123456789012345678901234567890123456789012}"#.to_string(),
            "integer beyond i128",
            r#"{"x":123456789012345678901234567890123456789012"#.len(),
        ),
        ("nesting beyond 512", deep, "nesting beyond 512 levels", 517),
    ];
    for (name, text, limit, offset) in cases {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("settings.json"), &text).unwrap();
        let err = store::load(tmp.path()).unwrap_err();
        match &err {
            ConfigError::Unsupported {
                limit: got,
                offset: at,
            } => {
                assert_eq!(*got, limit, "{name}");
                assert_eq!(*at, offset, "{name}");
            }
            other => panic!("{name}: unexpected {other:?}"),
        }
        assert_eq!(dir_names(tmp.path()), ["settings.json"], "{name}");
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("settings.json")).unwrap(),
            text,
            "{name}"
        );
    }
}

#[test]
fn syntactically_broken_documents_are_still_quarantined() {
    for text in ["{not json", "[1,", "{\"a\":\"\\q\"}", ""] {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("settings.json"), text).unwrap();
        assert_eq!(store::load(tmp.path()).unwrap(), Settings::default());
        let names = dir_names(tmp.path());
        assert_eq!(names.len(), 1, "{text:?}: {names:?}");
        assert!(names[0].starts_with("settings.json.corrupt-"), "{names:?}");
    }
}

#[test]
fn unreadable_and_unrenameable_settings_name_the_source_path() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("settings.json");
    std::fs::create_dir(&target).unwrap();
    match store::load(tmp.path()).unwrap_err() {
        ConfigError::Io { path, .. } => assert_eq!(path, target),
        other => panic!("unexpected {other:?}"),
    }
}
