use std::net::{Ipv4Addr, Ipv6Addr};
use thiserror::Error;
use url::{Host, Url};

pub const MAX_URL_LENGTH: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UrlValidationError {
    #[error("URL không được rỗng")]
    Empty,
    #[error("URL vượt quá độ dài tối đa {MAX_URL_LENGTH} ký tự")]
    TooLong,
    #[error("URL không đúng định dạng")]
    InvalidFormat,
    #[error("scheme không được hỗ trợ: chỉ chấp nhận http hoặc https")]
    UnsupportedScheme,
    #[error("URL thiếu tên miền hoặc địa chỉ host")]
    MissingHost,
    #[error("không chấp nhận địa chỉ nội bộ hoặc loopback (chống SSRF)")]
    ForbiddenHost,
}

pub fn validate_url(raw: &str) -> Result<Url, UrlValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UrlValidationError::Empty);
    }
    if trimmed.len() > MAX_URL_LENGTH {
        return Err(UrlValidationError::TooLong);
    }

    let parsed = Url::parse(trimmed).map_err(|_| UrlValidationError::InvalidFormat)?;
    match parsed.scheme() {
        "http" | "https" => {}
        _ => return Err(UrlValidationError::UnsupportedScheme),
    }

    let host = parsed.host().ok_or(UrlValidationError::MissingHost)?;
    if is_forbidden_host(&host) {
        return Err(UrlValidationError::ForbiddenHost);
    }

    Ok(parsed)
}

fn is_forbidden_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
        }
        Host::Ipv4(ip) => is_forbidden_ipv4(*ip),
        Host::Ipv6(ip) => is_forbidden_ipv6(*ip),
    }
}

fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    let is_cgnat = a == 100 && (b & 0b1100_0000) == 64;
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_cgnat
}

fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_forbidden_ipv4(mapped);
    }
    let seg0 = ip.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || is_unique_local || is_link_local
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_public_http_and_https_urls() {
        assert!(validate_url("https://example.com").is_ok());
        assert!(validate_url("http://example.com/path?a=1&b=2#sec").is_ok());
        assert!(validate_url("https://sub.domain.org:8443/v1/items").is_ok());
        assert!(validate_url("https://8.8.8.8/dns").is_ok());
    }

    #[test]
    fn rejects_empty_and_whitespace_urls() {
        assert_eq!(validate_url(""), Err(UrlValidationError::Empty));
        assert_eq!(validate_url("   "), Err(UrlValidationError::Empty));
    }

    #[test]
    fn rejects_url_exceeding_max_length() {
        let long_path = "a".repeat(MAX_URL_LENGTH);
        let raw = format!("https://example.com/{long_path}");
        assert_eq!(validate_url(&raw), Err(UrlValidationError::TooLong));
    }

    #[test]
    fn rejects_non_http_schemes() {
        assert_eq!(
            validate_url("javascript:alert(1)"),
            Err(UrlValidationError::UnsupportedScheme)
        );
        assert_eq!(
            validate_url("file:///etc/passwd"),
            Err(UrlValidationError::UnsupportedScheme)
        );
        assert_eq!(
            validate_url("ftp://example.com/file.zip"),
            Err(UrlValidationError::UnsupportedScheme)
        );
        assert_eq!(
            validate_url("data:text/html,<h1>hi</h1>"),
            Err(UrlValidationError::UnsupportedScheme)
        );
    }

    #[test]
    fn rejects_localhost_and_internal_domains() {
        for raw in [
            "http://localhost/admin",
            "https://LOCALHOST:8080/secret",
            "http://api.localhost/test",
            "http://db.local/status",
            "http://metadata.internal/latest",
        ] {
            assert_eq!(
                validate_url(raw),
                Err(UrlValidationError::ForbiddenHost),
                "expected ForbiddenHost for {raw}"
            );
        }
    }

    #[test]
    fn rejects_private_loopback_link_local_and_cgnat_ipv4() {
        for raw in [
            "http://127.0.0.1/",
            "http://127.1.2.3:8080/",
            "http://10.0.0.1/internal",
            "http://172.16.0.1/",
            "http://172.31.255.254/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://0.0.0.0/",
            "http://100.64.0.1/",
        ] {
            assert_eq!(
                validate_url(raw),
                Err(UrlValidationError::ForbiddenHost),
                "expected ForbiddenHost for {raw}"
            );
        }
    }

    #[test]
    fn rejects_private_loopback_and_ipv4_mapped_ipv6() {
        for raw in [
            "http://[::1]/",
            "http://[::]/",
            "http://[fc00::1]/",
            "http://[fd12:3456::1]/",
            "http://[fe80::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:10.0.0.5]/",
            "http://[::ffff:169.254.169.254]/",
        ] {
            assert_eq!(
                validate_url(raw),
                Err(UrlValidationError::ForbiddenHost),
                "expected ForbiddenHost for {raw}"
            );
        }
    }
}
