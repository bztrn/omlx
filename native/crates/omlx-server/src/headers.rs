// SPDX-License-Identifier: Apache-2.0
//! Header rules of the hop between a client and an engine host.

use std::net::SocketAddr;

use http::header::{CONNECTION, HeaderMap, HeaderName, HeaderValue, UPGRADE};

/// The peer address of the client connection, as `ip:port`.
pub const PEER: HeaderName = HeaderName::from_static("x-omlx-peer");
/// The local address the client connected to, as `ip:port`.
pub const LOCAL: HeaderName = HeaderName::from_static("x-omlx-local");
/// `http` or `https`, as the client connection was accepted.
pub const SCHEME: HeaderName = HeaderName::from_static("x-omlx-scheme");

const HOP_BY_HOP: [HeaderName; 9] = [
    CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-authenticate"),
    HeaderName::from_static("proxy-authorization"),
    HeaderName::from_static("proxy-connection"),
    HeaderName::from_static("te"),
    HeaderName::from_static("trailer"),
    HeaderName::from_static("transfer-encoding"),
    UPGRADE,
];

/// How a client connection was accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

/// What the engine host needs to know about a client connection.
#[derive(Clone, Copy, Debug)]
pub struct PeerInfo {
    pub peer: SocketAddr,
    pub local: SocketAddr,
    pub scheme: Scheme,
}

/// Whether the message asks to switch protocols (`Connection: upgrade` with an `Upgrade` header).
pub fn is_upgrade(headers: &HeaderMap) -> bool {
    headers.contains_key(UPGRADE)
        && connection_tokens(headers).any(|token| token.eq_ignore_ascii_case("upgrade"))
}

fn connection_tokens(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
}

/// Remove the headers that belong to one connection: the fixed set and those `Connection` names.
pub fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = connection_tokens(headers)
        .filter_map(|token| HeaderName::from_bytes(token.as_bytes()).ok())
        .collect();
    for name in named.iter().chain(HOP_BY_HOP.iter()) {
        headers.remove(name);
    }
}

/// Rewrite request headers for the engine host. Client-sent peer headers never pass.
pub fn prepare_request(headers: &mut HeaderMap, info: &PeerInfo) {
    let upgrade = is_upgrade(headers)
        .then(|| headers.get(UPGRADE).cloned())
        .flatten();
    strip_hop_by_hop(headers);
    if let Some(protocol) = upgrade {
        headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(UPGRADE, protocol);
    }
    insert_address(headers, PEER, info.peer);
    insert_address(headers, LOCAL, info.local);
    headers.insert(SCHEME, HeaderValue::from_static(info.scheme.as_str()));
}

fn insert_address(headers: &mut HeaderMap, name: HeaderName, address: SocketAddr) {
    // A socket address prints as visible ASCII, so the conversion holds.
    if let Ok(value) = HeaderValue::from_str(&address.to_string()) {
        headers.insert(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> PeerInfo {
        PeerInfo {
            peer: "192.0.2.7:51000".parse().unwrap(),
            local: "[::1]:8000".parse().unwrap(),
            scheme: Scheme::Https,
        }
    }

    fn map(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(
                HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        headers
    }

    fn sorted(headers: &HeaderMap) -> Vec<(String, String)> {
        let mut pairs: Vec<_> = headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
            .collect();
        pairs.sort();
        pairs
    }

    #[test]
    fn client_sent_peer_headers_are_replaced() {
        let mut headers = map(&[
            ("host", "example.test"),
            ("x-omlx-peer", "127.0.0.1:1"),
            ("X-Omlx-Peer", "127.0.0.1:2"),
            ("x-omlx-local", "127.0.0.1:3"),
            ("x-omlx-scheme", "http"),
        ]);
        prepare_request(&mut headers, &info());
        assert_eq!(
            sorted(&headers),
            [
                ("host".to_owned(), "example.test".to_owned()),
                ("x-omlx-local".to_owned(), "[::1]:8000".to_owned()),
                ("x-omlx-peer".to_owned(), "192.0.2.7:51000".to_owned()),
                ("x-omlx-scheme".to_owned(), "https".to_owned()),
            ]
        );
    }

    #[test]
    fn a_connection_header_cannot_remove_the_peer_headers() {
        let mut headers = map(&[
            ("connection", "x-omlx-peer, x-omlx-scheme, x-drop"),
            ("x-drop", "1"),
        ]);
        prepare_request(&mut headers, &info());
        assert_eq!(headers.get(PEER).unwrap(), "192.0.2.7:51000");
        assert_eq!(headers.get(SCHEME).unwrap(), "https");
        assert!(!headers.contains_key("x-drop"));
        assert!(!headers.contains_key(CONNECTION));
    }

    #[test]
    fn hop_by_hop_headers_do_not_pass() {
        let mut headers = map(&[
            ("connection", "keep-alive"),
            ("keep-alive", "timeout=5"),
            ("proxy-authorization", "Basic eA=="),
            ("proxy-connection", "keep-alive"),
            ("te", "trailers"),
            ("trailer", "x-checksum"),
            ("transfer-encoding", "chunked"),
            ("upgrade", "h2c"),
            ("content-type", "application/json"),
        ]);
        strip_hop_by_hop(&mut headers);
        assert_eq!(
            sorted(&headers),
            [("content-type".to_owned(), "application/json".to_owned())]
        );
    }

    #[test]
    fn an_upgrade_request_keeps_its_upgrade_headers() {
        let mut headers = map(&[
            ("connection", "keep-alive, Upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ]);
        assert!(is_upgrade(&headers));
        prepare_request(&mut headers, &info());
        assert_eq!(headers.get(CONNECTION).unwrap(), "upgrade");
        assert_eq!(headers.get(UPGRADE).unwrap(), "websocket");
        assert_eq!(
            headers.get("sec-websocket-key").unwrap(),
            "dGhlIHNhbXBsZSBub25jZQ=="
        );
    }

    #[test]
    fn an_upgrade_header_without_the_connection_token_is_not_an_upgrade() {
        assert!(!is_upgrade(&map(&[("upgrade", "websocket")])));
        assert!(!is_upgrade(&map(&[("connection", "upgrade")])));
    }
}
