// SPDX-License-Identifier: Apache-2.0
//! Host checks from `omlx/utils/network.py` used by settings validation.

use std::net::IpAddr;

fn is_valid_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

/// `is_valid_hostname`.
pub fn is_valid_hostname(value: &str) -> bool {
    if value.is_empty() || value.len() > 253 {
        return false;
    }
    let candidate = value.strip_suffix('.').unwrap_or(value);
    let labels: Vec<&str> = candidate.split('.').collect();
    if labels.len() > 1
        && !labels
            .last()
            .is_some_and(|l| l.bytes().any(|b| b.is_ascii_alphabetic()))
    {
        return false;
    }
    labels.iter().all(|label| is_valid_label(label))
}

fn is_dotted_digits(value: &str) -> bool {
    let mut parts = value.split('.');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    digits(first) && !rest.is_empty() && rest.iter().all(|p| digits(p))
}

/// `is_valid_bind_host`.
pub fn is_valid_bind_host(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    if value.parse::<IpAddr>().is_ok() {
        return true;
    }
    if is_dotted_digits(value) {
        return false;
    }
    is_valid_hostname(value)
}

/// `is_loopback_bind_host`.
pub fn is_loopback_bind_host(value: &str) -> bool {
    let candidate = value.trim();
    if candidate.is_empty() {
        return false;
    }
    if candidate.trim_end_matches('.').to_lowercase() == "localhost" {
        return true;
    }
    match candidate.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(IpAddr::V6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

/// `is_loopback_bind`: every comma-separated host is loopback-only.
pub fn is_loopback_bind(value: &str) -> bool {
    let hosts: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .collect();
    !hosts.is_empty() && hosts.iter().all(|h| is_loopback_bind_host(h))
}
