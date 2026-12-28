use crate::error::{api_error, ApiResult};
use anyhow::{ensure, Context};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sha2::Sha256;
use url::{Host, Url};

// Preserve path separators and RFC 3986 unreserved characters in object keys.
pub fn encoded_key(key: &str) -> String {
    const PATH: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(key, PATH).to_string()
}

#[derive(Clone)]
pub struct Signing {
    mac: Hmac<Sha256>,
    pub ttl: u32,
}

impl Signing {
    pub fn new(secret: &str, ttl: u32) -> anyhow::Result<Self> {
        ensure!(
            secret.len() >= 32,
            "LINK_SIGNING_KEY must contain at least 32 bytes"
        );
        ensure!(ttl > 0, "LINK_TTL_SECONDS must be positive");
        Ok(Self {
            mac: Hmac::new_from_slice(secret.as_bytes())?,
            ttl,
        })
    }

    // Sign the application path and the entire query, excluding only the final tag.
    pub fn sign(&self, path: &str, expires: i64) -> String {
        let separator = if path.contains('?') { '&' } else { '?' };
        let target = format!("{path}{separator}exp={expires}");
        let mut mac = self.mac.clone();
        mac.update(target.as_bytes());
        let tag = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("{target}&sig={tag}")
    }

    fn verify(&self, uri: &Uri, now: i64) -> ApiResult<()> {
        let invalid = || api_error(StatusCode::FORBIDDEN, "缺少或无效的链接签名");
        let (target, tag) = uri
            .path_and_query()
            .and_then(|v| v.as_str().rsplit_once("&sig="))
            .ok_or_else(invalid)?;
        let tag = URL_SAFE_NO_PAD.decode(tag).map_err(|_| invalid())?;
        let mut mac = self.mac.clone();
        mac.update(target.as_bytes());
        mac.verify_slice(&tag).map_err(|_| invalid())?;
        let expires = target
            .rsplit(['?', '&'])
            .next()
            .and_then(|v| v.strip_prefix("exp="))
            .and_then(|v| v.parse::<i64>().ok())
            .ok_or_else(invalid)?;
        if now >= expires {
            return Err(api_error(StatusCode::GONE, "媒体链接已过期，请重新获取"));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Referers {
    exact: Vec<String>,
    suffixes: Vec<String>,
    allow_empty: bool,
}

impl Referers {
    pub fn new(list: &str, allow_empty: bool, public_base: Option<&str>) -> anyhow::Result<Self> {
        let mut rules = Self {
            exact: Vec::new(),
            suffixes: Vec::new(),
            allow_empty,
        };
        for entry in list.split(',').map(str::trim) {
            let wildcard = entry.strip_prefix("*.");
            let name = wildcard.unwrap_or(entry).trim_end_matches('.');
            ensure!(
                !name.contains('*') && !name.contains("..") && !name.starts_with('.'),
                "invalid REFERER_ALLOWLIST host"
            );
            let host = Host::parse(name).context("invalid REFERER_ALLOWLIST host")?;
            if wildcard.is_some() {
                ensure!(
                    matches!(host, Host::Domain(_)),
                    "wildcard requires a domain"
                );
                rules.suffixes.push(format!(".{host}"));
            } else {
                rules.exact.push(host.to_string());
            }
        }
        if let Some(base) = public_base {
            let url = Url::parse(base).context("invalid PUBLIC_BASE_URL")?;
            let host = url.host_str().context("PUBLIC_BASE_URL requires a host")?;
            rules.exact.push(host.trim_end_matches('.').to_owned());
        }
        Ok(rules)
    }

    fn allows(&self, headers: &HeaderMap) -> bool {
        let mut values = headers.get_all(header::REFERER).iter();
        let Some(value) = values.next() else {
            return self.allow_empty;
        };
        if values.next().is_some() {
            return false;
        }
        let Ok(value) = value.to_str() else {
            return false;
        };
        if value.trim().is_empty() {
            return self.allow_empty;
        }
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.trim_end_matches('.');
        // The gallery uses the current origin even with a separate public image host.
        let same_site = headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.parse::<http::uri::Authority>().ok())
            .is_some_and(|authority| {
                let port =
                    authority
                        .port_u16()
                        .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
                host.eq_ignore_ascii_case(authority.host().trim_end_matches('.'))
                    && Some(port) == url.port_or_known_default()
            });
        same_site
            || self.exact.iter().any(|rule| host == rule)
            || self
                .suffixes
                .iter()
                .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len())
    }
}

#[derive(Clone, Default)]
pub struct LinkPolicy {
    pub public_base_url: Option<String>,
    pub signing: Option<Signing>,
    pub referers: Option<Referers>,
}

impl LinkPolicy {
    pub fn public_url(&self, path: &str) -> String {
        self.public_base_url
            .as_ref()
            .map(|base| format!("{}{}", base.trim_end_matches('/'), path))
            .unwrap_or_else(|| path.to_owned())
    }

    pub fn protected(&self) -> bool {
        self.signing.is_some() || self.referers.is_some()
    }

    pub fn authorize(&self, uri: &Uri, headers: &HeaderMap, now: i64) -> ApiResult<()> {
        if let Some(signer) = &self.signing {
            signer.verify(uri, now)?;
        }
        if self
            .referers
            .as_ref()
            .is_some_and(|rules| !rules.allows(headers))
        {
            return Err(api_error(
                StatusCode::FORBIDDEN,
                "图片来源不在 Referer 白名单内",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn signed_path_query_and_deadline_are_bound() {
        let signer = Signing::new(&Uuid::new_v4().to_string(), 60).unwrap();
        for path in [
            "/i/a.jpg",
            "/v/a.jpg?w=80&f=webp",
            "/i/users/1/a.jpg?thumbnail=1",
        ] {
            let signed = signer.sign(path, 100);
            let uri = signed.parse().unwrap();
            signer.verify(&uri, 99).unwrap();
            for now in [100, 101] {
                assert_eq!(signer.verify(&uri, now).unwrap_err().0, StatusCode::GONE);
            }
            for modified in [
                path.to_owned(),
                signed.replace("a.jpg", "b.jpg"),
                signed.replace("exp=100", "exp=101"),
                format!("{signed}&q=50"),
                signed.replace("/i/", "/v/").replace("w=80", "w=81"),
            ] {
                assert_eq!(
                    signer.verify(&modified.parse().unwrap(), 99).unwrap_err().0,
                    StatusCode::FORBIDDEN
                );
            }
        }
    }

    #[test]
    fn allowlist_matches_hosts_and_subdomains_only() {
        let rules = Referers::new(
            "example.org, *.Example.com",
            false,
            Some("https://cdn.example.net"),
        )
        .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "gallery.test:5173".parse().unwrap());
        assert!(!rules.allows(&headers));
        for allowed in [
            "https://EXAMPLE.ORG:443/path",
            "http://a.b.example.com:8080/",
            "https://sub.example.com./",
            "https://cdn.example.net",
            "http://gallery.test:5173/",
        ] {
            headers.insert(header::REFERER, allowed.parse().unwrap());
            assert!(rules.allows(&headers), "{allowed}");
        }
        for denied in [
            "",
            "https://gallery.test:3000/",
            "https://sub.example.org",
            "https://example.com",
            "https://badexample.com",
            "https://a.example.com.other.test",
            "https://example.org@other.test",
            "https://other.test/?example.org",
            "ftp://example.org",
            "null",
        ] {
            headers.insert(header::REFERER, denied.parse().unwrap());
            assert!(!rules.allows(&headers), "{denied}");
        }
        let allow_empty = Referers::new("example.org", true, None).unwrap();
        assert!(allow_empty.allows(&HeaderMap::new()));
        assert!(!allow_empty.allows(&headers));
        for bad in ["*", "*.127.0.0.1", "https://example.org", "a.*.org", ","] {
            assert!(Referers::new(bad, true, None).is_err());
        }
    }
}
