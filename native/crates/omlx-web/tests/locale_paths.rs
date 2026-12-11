// SPDX-License-Identifier: Apache-2.0
use omlx_web::{ShellRenderer, StaticVersion};

const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../apps/omlx-web/omlx_web"
);

#[test]
fn languages_outside_i18n_fall_back_to_english() {
    let renderer = ShellRenderer::new(PACKAGE, StaticVersion::Fixed(1)).unwrap();
    let english = renderer.locale("en");
    assert_eq!(english.len(), 2515);
    assert_ne!(renderer.locale("de"), english);
    assert_eq!(renderer.locale("de").len(), 2515);
    for language in ["xx", "../i18n/de", "de/../de", "/etc/passwd", ""] {
        assert_eq!(renderer.locale(language), english, "{language:?}");
    }
}

#[test]
fn missing_package_is_a_locale_error() {
    let err = ShellRenderer::new("/nonexistent-omlx-web", StaticVersion::Fixed(1)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "/nonexistent-omlx-web/i18n/en.json: No such file or directory (os error 2)"
    );
}
