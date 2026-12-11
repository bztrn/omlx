// SPDX-License-Identifier: Apache-2.0
//! Route ownership: which implementation answers a request.

use http::Method;

pub use crate::route_table::BUILTIN;

/// The implementation that answers a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The Python engine host answers.
    Python,
    /// Python answers; the native handler runs beside it for comparison.
    Shadow,
    /// The front door answers.
    Native,
}

/// Routes that change owner together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteGroup {
    Docs,
    Health,
    Models,
    Chat,
    Completions,
    Messages,
    Responses,
    Embeddings,
    Rerank,
    Decisions,
    Tokenize,
    Mcp,
    WebSearch,
    Audio,
    WebUi,
    AdminAuth,
    AdminModels,
    AdminSettings,
    AdminLogs,
    AdminCache,
    AdminDownloads,
    AdminBench,
    AdminQuant,
}

/// One route of the public surface and its owner.
#[derive(Clone, Debug)]
pub struct RouteRule {
    pub method: Method,
    /// A FastAPI path template: `{name}` is one segment, `{name:path}` the rest of the path.
    pub pattern: &'static str,
    pub group: RouteGroup,
    pub default: Owner,
}

/// Whether `path` (already percent-decoded) matches the FastAPI path template `pattern`.
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let mut rest = path;
    let mut template = pattern;
    loop {
        let Some(open) = template.find('{') else {
            return rest == template;
        };
        let Some(after_literal) = rest.strip_prefix(&template[..open]) else {
            return false;
        };
        let Some(close) = template[open..].find('}') else {
            return false;
        };
        let name = &template[open + 1..open + close];
        template = &template[open + close + 1..];
        if name.ends_with(":path") {
            // Starlette's path converter is `.*`: with a literal tail the last occurrence wins.
            return match template {
                "" => true,
                tail => after_literal.ends_with(tail),
            };
        }
        let end = after_literal.find('/').unwrap_or(after_literal.len());
        if end == 0 {
            return false;
        }
        rest = &after_literal[end..];
    }
}

/// The first rule that matches, in table order, as Starlette resolves routes.
pub fn find<'a>(rules: &'a [RouteRule], method: &Method, path: &str) -> Option<&'a RouteRule> {
    rules
        .iter()
        .find(|rule| rule.method == *method && pattern_matches(rule.pattern, path))
}

/// The owner of a request. A path without a rule belongs to Python, which also
/// serves the opt-in cluster routers and answers 404 and 405 itself.
pub fn owner(rules: &[RouteRule], method: &Method, path: &str) -> Owner {
    find(rules, method, path).map_or(Owner::Python, |rule| rule.default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_table_lists_the_python_surface() {
        assert_eq!(BUILTIN.len(), 161);
        assert!(BUILTIN.iter().all(|rule| rule.default == Owner::Python));
    }

    #[test]
    fn literal_and_parameter_segments() {
        assert!(pattern_matches("/health", "/health"));
        assert!(!pattern_matches("/health", "/health/"));
        assert!(pattern_matches(
            "/v1/responses/{response_id}",
            "/v1/responses/resp_1"
        ));
        assert!(!pattern_matches(
            "/v1/responses/{response_id}",
            "/v1/responses/"
        ));
        assert!(!pattern_matches(
            "/v1/responses/{response_id}",
            "/v1/responses/a/b"
        ));
        assert!(pattern_matches(
            "/admin/api/models/{model_id}/profiles/{name}/apply",
            "/admin/api/models/m/profiles/p/apply"
        ));
    }

    #[test]
    fn path_parameters_take_slashes_and_may_be_empty() {
        assert!(pattern_matches(
            "/v1/models/{model_id:path}",
            "/v1/models/org/name"
        ));
        assert!(pattern_matches(
            "/admin/static/{path:path}",
            "/admin/static/"
        ));
        assert!(!pattern_matches(
            "/admin/static/{path:path}",
            "/admin/static"
        ));
    }

    #[test]
    fn first_match_wins_and_method_must_match() {
        let status = find(BUILTIN, &Method::GET, "/v1/models/status");
        assert_eq!(status.map(|rule| rule.pattern), Some("/v1/models/status"));
        let load = find(BUILTIN, &Method::POST, "/v1/models/org/load");
        assert_eq!(
            load.map(|rule| rule.pattern),
            Some("/v1/models/{model_id}/load")
        );
        let realtime = find(BUILTIN, &Method::GET, "/v1/realtime");
        assert_eq!(realtime.map(|rule| rule.group), Some(RouteGroup::Audio));
        assert!(find(BUILTIN, &Method::PUT, "/health").is_none());
    }

    #[test]
    fn a_path_without_a_rule_belongs_to_python() {
        assert_eq!(
            owner(BUILTIN, &Method::GET, "/api/cluster/node_id"),
            Owner::Python
        );
        let native = [RouteRule {
            method: Method::GET,
            pattern: "/health",
            group: RouteGroup::Health,
            default: Owner::Native,
        }];
        assert_eq!(owner(&native, &Method::GET, "/health"), Owner::Native);
        assert_eq!(owner(&native, &Method::GET, "/other"), Owner::Python);
    }
}
