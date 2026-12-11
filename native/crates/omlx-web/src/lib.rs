// SPDX-License-Identifier: Apache-2.0
//! The admin web shells (`login.html`, `dashboard.html`, `chat.html`) rendered
//! with minijinja exactly as `apps/omlx-web/omlx_web/routes.py` renders them
//! with jinja2.

mod pyfmt;

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use minijinja::Value;
use minijinja::{AutoEscape, Environment, Error, ErrorKind};

/// Errors from loading locales or rendering a shell.
#[derive(Debug, thiserror::Error)]
pub enum WebError {
    /// `en.json` could not be read or is not a JSON object of strings.
    #[error("{path}: {message}")]
    Locale { path: PathBuf, message: String },
    /// minijinja failed to load or render a template.
    #[error(transparent)]
    Template(#[from] Error),
}

/// One of the three shell pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Login,
    Dashboard,
    Chat,
}

impl Page {
    /// Template file name.
    pub fn template(self) -> &'static str {
        match self {
            Page::Login => "login.html",
            Page::Dashboard => "dashboard.html",
            Page::Chat => "chat.html",
        }
    }
}

/// How `static(path)` computes the cache-busting query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaticVersion {
    /// `?v=<mtime>` of the file under this directory; no query when it is not a file.
    FileMtime(PathBuf),
    /// `?v=<n>` for every path.
    Fixed(u64),
}

/// Per-request values the Python host supplies.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShellContext {
    /// UI language code, e.g. `en` or `pt-BR`.
    pub language: String,
    /// Server version string.
    pub version: String,
    /// `auth.api_key`, if one is set.
    pub main_api_key: Option<String>,
    /// What `custom_theme()` returns.
    pub custom_theme: Option<serde_json::Value>,
}

type Locale = indexmap::IndexMap<String, String>;

/// Renders the shells from an `omlx_web` package directory.
#[derive(Debug, Clone)]
pub struct ShellRenderer {
    package_dir: PathBuf,
    static_version: StaticVersion,
    english: Locale,
}

fn read_locale(path: &Path) -> Result<Locale, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn safe_relative(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    path.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| path.to_path_buf())
}

impl ShellRenderer {
    /// `package_dir` holds `templates/`, `i18n/` and `static/`.
    pub fn new(
        package_dir: impl Into<PathBuf>,
        static_version: StaticVersion,
    ) -> Result<Self, WebError> {
        let package_dir = package_dir.into();
        let path = package_dir.join("i18n").join("en.json");
        let english = read_locale(&path).map_err(|message| WebError::Locale { path, message })?;
        Ok(Self {
            package_dir,
            static_version,
            english,
        })
    }

    /// `_load_locale`: English overlaid with `<language>.json`; English alone
    /// when that file is missing, unreadable or names a path outside `i18n/`.
    pub fn locale(&self, language: &str) -> Locale {
        let mut locale = self.english.clone();
        if language != "en"
            && let Some(file) = safe_relative(&format!("{language}.json"))
            && file.components().count() == 1
            && let Ok(overlay) = read_locale(&self.package_dir.join("i18n").join(file))
        {
            locale.extend(overlay);
        }
        locale
    }

    fn static_url(&self, path: &str) -> String {
        match &self.static_version {
            StaticVersion::Fixed(v) => format!("/admin/static/{path}?v={v}"),
            StaticVersion::FileMtime(dir) => {
                let mtime = safe_relative(path)
                    .and_then(|p| std::fs::metadata(dir.join(p)).ok())
                    .filter(std::fs::Metadata::is_file)
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                match mtime {
                    Some(d) => format!("/admin/static/{path}?v={}", d.as_secs()),
                    None => format!("/admin/static/{path}"),
                }
            }
        }
    }

    /// Renders `page` as the `/admin` routes do.
    pub fn render(&self, page: Page, ctx: &ShellContext) -> Result<String, WebError> {
        let locale = self.locale(&ctx.language);
        let mut env = Environment::new();
        let templates = self.package_dir.join("templates");
        env.set_loader(move |name| match safe_relative(name) {
            Some(rel) => match std::fs::read_to_string(templates.join(rel)) {
                Ok(text) => Ok(Some(text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(
                    Error::new(ErrorKind::InvalidOperation, "cannot read template").with_source(e),
                ),
            },
            None => Ok(None),
        });
        env.set_auto_escape_callback(|name| {
            if name.ends_with(".html") {
                AutoEscape::Custom("markupsafe".into())
            } else {
                AutoEscape::None
            }
        });
        env.set_formatter(pyfmt::formatter);
        env.add_filter("tojson", pyfmt::tojson);
        env.add_filter("forceescape", pyfmt::forceescape);
        env.set_unknown_method_callback(pyfmt::str_methods);
        env.add_global("locale_json", Value::from(pyfmt::dumps_non_ascii(&locale)));
        env.add_global("current_lang", Value::from(ctx.language.as_str()));
        env.add_global("version", Value::from(ctx.version.as_str()));
        let theme = ctx
            .custom_theme
            .as_ref()
            .map(pyfmt::from_json)
            .unwrap_or(Value::from(()));
        env.add_function("custom_theme", move || theme.clone());
        env.add_function("t", move |key: String| match locale.get(&key) {
            Some(text) => text.clone(),
            None => key,
        });
        let urls = self.clone();
        env.add_function("static", move |path: String| urls.static_url(&path));
        let key = ctx.main_api_key.as_deref();
        let page_ctx = match page {
            Page::Login => Value::from_pairs([(
                "api_key_configured",
                Value::from(key.is_some_and(|k| !k.is_empty())),
            )]),
            Page::Dashboard => Value::from_pairs(Vec::<(&str, Value)>::new()),
            Page::Chat => Value::from_pairs([("api_key", Value::from(key.unwrap_or("")))]),
        };
        Ok(env.get_template(page.template())?.render(page_ctx)?)
    }
}
