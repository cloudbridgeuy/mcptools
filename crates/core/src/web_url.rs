use reqwest::Url;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UrlParts {
    pub href: String,
    pub origin: String,
    pub protocol: String,
    pub username: String,
    pub password: String,
    pub host: String,
    pub hostname: String,
    pub port: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
}

impl UrlParts {
    fn from_url(url: &Url) -> Self {
        let hostname = url.host_str().unwrap_or_default().to_string();
        let port = url.port().map(|p| p.to_string()).unwrap_or_default();
        let host = if port.is_empty() {
            hostname.clone()
        } else {
            format!("{hostname}:{port}")
        };
        Self {
            href: url.as_str().to_string(),
            origin: url.origin().ascii_serialization(),
            protocol: format!("{}:", url.scheme()),
            username: url.username().to_string(),
            password: url.password().unwrap_or_default().to_string(),
            host,
            hostname,
            port,
            pathname: url.path().to_string(),
            search: prefixed('?', url.query()),
            hash: prefixed('#', url.fragment()),
        }
    }
}

fn prefixed(mark: char, value: Option<&str>) -> String {
    match value {
        Some(text) if !text.is_empty() => format!("{mark}{text}"),
        _ => String::new(),
    }
}

pub fn parse_url(input: &str, base: Option<&str>) -> Option<UrlParts> {
    let url = match base {
        Some(base) => Url::parse(base).ok()?.join(input).ok()?,
        None => Url::parse(input).ok()?,
    };
    Some(UrlParts::from_url(&url))
}

pub fn set_url_part(href: &str, part: &str, value: &str) -> Option<UrlParts> {
    let mut url = Url::parse(href).ok()?;
    match part {
        "href" => url = Url::parse(value).ok()?,
        "protocol" => {
            let _ = url.set_scheme(value.trim_end_matches(':'));
        }
        "username" => {
            let _ = url.set_username(value);
        }
        "password" => {
            let _ = url.set_password((!value.is_empty()).then_some(value));
        }
        "hostname" => {
            let _ = url.set_host(Some(value));
        }
        "host" => {
            match value
                .rsplit_once(':')
                .filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit()))
            {
                Some((hostname, port)) => {
                    let _ = url.set_host(Some(hostname));
                    let _ = url.set_port(port.parse().ok());
                }
                None => {
                    let _ = url.set_host(Some(value));
                }
            }
        }
        "port" => {
            let _ = url.set_port(if value.is_empty() {
                None
            } else {
                value.parse().ok()
            });
        }
        "pathname" => url.set_path(value),
        "search" => {
            let query = value.strip_prefix('?').unwrap_or(value);
            url.set_query((!query.is_empty()).then_some(query));
        }
        "hash" => {
            let fragment = value.strip_prefix('#').unwrap_or(value);
            url.set_fragment((!fragment.is_empty()).then_some(fragment));
        }
        _ => return None,
    }
    Some(UrlParts::from_url(&url))
}

pub fn parse_query(query: &str) -> Vec<(String, String)> {
    let escaped = query.replace('#', "%23");
    Url::parse(&format!("http://q.invalid/?{escaped}"))
        .map(|url| {
            url.query_pairs()
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}

pub fn serialize_query(pairs: &[(String, String)]) -> String {
    let mut url = Url::parse("http://q.invalid/").expect("static url");
    url.query_pairs_mut().extend_pairs(pairs);
    url.query().unwrap_or_default().to_string()
}

pub fn decode_utf8(bytes: &[u8], fatal: bool) -> Option<String> {
    if fatal {
        String::from_utf8(bytes.to_vec()).ok()
    } else {
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_components_and_resolves_relative() {
        let parts = parse_url("https://u:p@Example.com:8443/a/../b?x=1#f", None).unwrap();
        assert_eq!(parts.host, "example.com:8443");
        assert_eq!(parts.pathname, "/b");
        assert_eq!(parts.search, "?x=1");
        assert_eq!(parts.hash, "#f");
        assert_eq!(parts.origin, "https://example.com:8443");
        let rel = parse_url("../up", Some("https://example.com/a/b/c")).unwrap();
        assert_eq!(rel.href, "https://example.com/a/up");
        assert!(parse_url("not a url", None).is_none());
    }

    #[test]
    fn setters_normalize_and_clear() {
        let parts = set_url_part("http://example.com/a?x=1#h", "search", "").unwrap();
        assert_eq!(parts.href, "http://example.com/a#h");
        let parts = set_url_part(&parts.href, "pathname", "/x y").unwrap();
        assert_eq!(parts.pathname, "/x%20y");
        assert!(set_url_part(&parts.href, "bogus", "").is_none());
    }

    #[test]
    fn query_round_trips_form_encoding() {
        let pairs = parse_query("a=1&b=x+y&c=%26&d=#");
        assert_eq!(pairs[1].1, "x y");
        assert_eq!(pairs[2].1, "&");
        assert_eq!(pairs[3].1, "#");
        assert_eq!(serialize_query(&pairs[..3]), "a=1&b=x+y&c=%26");
    }

    #[test]
    fn utf8_decoding_replaces_or_rejects_invalid_bytes() {
        assert_eq!(decode_utf8(&[0x68, 0xff], false).unwrap(), "h\u{fffd}");
        assert!(decode_utf8(&[0x68, 0xff], true).is_none());
    }
}
