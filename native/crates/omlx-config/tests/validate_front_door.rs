// SPDX-License-Identifier: Apache-2.0
use omlx_config::Settings;
use omlx_config::pyjson::Value;

#[test]
fn front_door_defaults_to_python() {
    let settings = Settings::default();
    assert_eq!(settings.server.front_door.as_str(), Some("python"));
    assert!(settings.validate().unwrap().is_empty());
}

#[test]
fn invalid_front_door_is_reported_like_python() {
    let mut settings = Settings::default();
    settings.server.front_door = Value::Str("caddy".into());
    assert_eq!(
        settings.validate().unwrap(),
        ["Invalid front_door: caddy (must be one of ['python', 'native'])"]
    );
}
