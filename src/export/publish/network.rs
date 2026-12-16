//! Explicitly requested external checks / downloads only. Resolve and filter
//! in the connector itself so DNS changes cannot bypass the address check.
use super::text;
use crate::desktop::media::MAX_IMAGE_BYTES;
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};
use url::{Host, Url};

#[derive(Debug)]
struct PublicResolver;

impl Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = DefaultResolver::default().resolve(uri, config, timeout)?;
        if addresses.iter().all(|address| public_ip(address.ip())) {
            Ok(addresses)
        } else {
            Err(ureq::Error::HostNotFound)
        }
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(addr) => {
            let [a, b, c, _] = addr.octets();
            !(addr.is_loopback()
                || addr.is_private()
                || addr.is_link_local()
                || addr.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && matches!(b, 18 | 19))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99))))
        }
        IpAddr::V6(addr) => {
            let [a, b, ..] = addr.segments();
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && a != 0x3fff
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
        }
    }
}

fn allowed(url: &Url, download: bool) -> bool {
    if !(url.scheme() == "https" || (!download && url.scheme() == "http"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    match url.host() {
        Some(Host::Domain(domain)) => {
            let name = domain.trim_end_matches('.');
            name.contains('.')
                && ![".localhost", ".local", ".internal", ".home.arpa", ".lan"]
                    .iter()
                    .any(|ending| name.ends_with(ending))
        }
        Some(Host::Ipv4(ip)) => public_ip(ip.into()),
        Some(Host::Ipv6(ip)) => public_ip(ip.into()),
        None => false,
    }
}

pub(crate) struct Web {
    client: ureq::Agent,
    english: bool,
    remaining: usize,
    started: Instant,
}

impl Web {
    pub(crate) fn new(english: bool) -> Self {
        let cfg = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(4)))
            .timeout_global(Some(Duration::from_secs(10)))
            .max_response_header_size(32 * 1024)
            .build();
        Self {
            client: ureq::Agent::with_parts(cfg, DefaultConnector::default(), PublicResolver),
            english,
            remaining: 128,
            started: Instant::now(),
        }
    }

    pub(crate) fn fetch(
        &mut self,
        raw: &str,
        download: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let english = self.english;
        let invalid = || text(english, "网址或重定向地址无效", "Invalid URL or redirect");
        let failed = || {
            text(
                english,
                "未能连接，请检查网络或网址",
                "Could not connect. Check your network or the URL",
            )
        };
        let mut url = Url::parse(raw).map_err(|_| invalid())?;
        let mut fallback = false;
        for _ in 0..=4 {
            if download && url.scheme() != "https" {
                return Err(text(
                    english,
                    "仅支持下载 HTTPS 图片",
                    "Downloads require HTTPS",
                ));
            }
            if !allowed(&url, download) {
                return Err(text(
                    english,
                    "已跳过非公开地址、自定义端口或含登录信息的网址",
                    "Skipped a private URL, custom port or embedded credentials",
                ));
            }
            if self.remaining == 0 || self.started.elapsed() >= Duration::from_secs(90) {
                return Err(text(
                    english,
                    "已达到联网请求或时间上限",
                    "Online request or time limit reached",
                ));
            }
            if cancelled() {
                return Err(super::cancelled_message(english));
            }
            self.remaining -= 1;
            url.set_fragment(None);
            let request = if download {
                self.client.get(url.as_str())
            } else if fallback {
                self.client.get(url.as_str()).header("Range", "bytes=0-0")
            } else {
                self.client.head(url.as_str())
            };
            let mut result = request.call().map_err(|_| failed())?;
            let status = result.status();
            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                let location = result
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(invalid)?;
                url = url.join(location).map_err(|_| invalid())?;
                continue;
            }
            if !download && !fallback && matches!(status.as_u16(), 405 | 501) {
                fallback = true;
                continue;
            }
            if !status.is_success() {
                return Err(format!("HTTP {}", status.as_u16()));
            }
            if !download {
                return Ok(Vec::new());
            }
            return result
                .body_mut()
                .with_config()
                .limit(MAX_IMAGE_BYTES as u64)
                .read_to_vec()
                .map_err(|_| {
                    text(
                        english,
                        "图片下载失败或超过 20 MiB",
                        "Download failed or image exceeds 20 MiB",
                    )
                });
        }
        Err(text(english, "重定向次数过多", "Too many redirects"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_nonpublic_urls_before_connecting() {
        for raw in [
            "http://localhost/",
            "https://127.0.0.1",
            "http://2130706433/",
            "http://169.254.169.254/",
            "https://192.168.1.1",
            "https://[::1]",
            "https://[::ffff:7f00:1]",
            "https://[fd00::1]",
            "https://10.0.0.2",
            "https://example.com:9000",
            "https://name:key@example.org",
            "file:///tmp/p.png",
            "https://x.local.",
            "https://100.64.0.1",
        ] {
            let url = Url::parse(raw).unwrap();
            assert!(!allowed(&url, false), "{raw}");
            assert!(!allowed(&url, true), "{raw}");
        }
        assert!(allowed(
            &Url::parse("https://example.org/图.png").unwrap(),
            true
        ));
        let plain = Url::parse("http://example.org/a").unwrap();
        assert!(allowed(&plain, false));
        assert!(!allowed(&plain, true));
        assert!(!allowed(&plain.join("//127.0.0.1/b").unwrap(), false));
    }
}
