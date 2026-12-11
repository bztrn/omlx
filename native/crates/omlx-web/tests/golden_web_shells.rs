// SPDX-License-Identifier: Apache-2.0
use omlx_web::{Page, ShellContext, ShellRenderer, StaticVersion};
use sha2::{Digest, Sha256};

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/web_shells"
);
const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../apps/omlx-web/omlx_web"
);

#[test]
fn renders_like_jinja2() {
    let text = std::fs::read_to_string(format!("{GOLDENS}/renders.jsonl")).unwrap();
    let cases: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(cases.len(), 36);
    let mut mismatched = Vec::new();
    for case in &cases {
        let renderer = ShellRenderer::new(
            PACKAGE,
            StaticVersion::Fixed(case["static_version"].as_u64().unwrap()),
        )
        .unwrap();
        let page = match case["page"].as_str().unwrap() {
            "login.html" => Page::Login,
            "dashboard.html" => Page::Dashboard,
            _ => Page::Chat,
        };
        let ctx = ShellContext {
            language: case["language"].as_str().unwrap().to_string(),
            version: case["version"].as_str().unwrap().to_string(),
            main_api_key: case["main_api_key"].as_str().map(str::to_string),
            custom_theme: Some(case["custom_theme"].clone()).filter(|v| !v.is_null()),
        };
        let html = renderer.render(page, &ctx).unwrap();
        let digest: String = Sha256::digest(html.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if digest != case["sha256"].as_str().unwrap()
            || html.len() as u64 != case["length"].as_u64().unwrap()
        {
            let out = format!(
                "{}/web-shell-mismatch-{}-{}",
                env!("CARGO_TARGET_TMPDIR"),
                ctx.language,
                page.template()
            );
            std::fs::write(&out, &html).unwrap();
            mismatched.push(out);
        }
    }
    assert_eq!(mismatched, Vec::<String>::new());
}
