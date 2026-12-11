// SPDX-License-Identifier: Apache-2.0
use omlx_config::Settings;

#[test]
fn invalid_memory_guard_tier_is_reported_like_python() {
    let mut settings = Settings::default();
    settings.memory.memory_guard_tier = "bogus".into();
    assert_eq!(
        settings.validate().unwrap(),
        [
            "Invalid memory_guard_tier: bogus (must be one of ['aggressive', 'balanced', 'custom', 'safe'])"
        ]
    );
}
