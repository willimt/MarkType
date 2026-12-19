//! Single-part S3, Tencent COS and Aliyun OSS uploads. Credentials and response bodies never
//! enter the document or the user-facing error text.

use super::media::{ImagePayload, MAX_IMAGE_BYTES, MediaFormat};
use crate::preferences::{S3Settings, StorageProvider};
use ring::hmac;
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use ureq::http::{HeaderValue, Request, StatusCode};
use url::{Position, Url};

fn message(english: bool, en: &str, zh: &str) -> String {
    if english { en } else { zh }.to_owned()
}

/// S3 SigV4 escapes UTF-8 bytes, not characters. Keep key separators intact.
fn encode_path(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn safe_segment(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..")
        && segment.trim() == segment
        && !segment.contains(['/', '\\', '%', '?', '#', ':'])
        && !segment.chars().any(char::is_control)
}

#[derive(Clone)]
struct Base {
    authority: String,
    path: String,
}

impl Base {
    fn parse(raw: &str) -> Option<Self> {
        // Inspect the original path before URL parsing can remove dot segments
        // or treat backslashes as slashes. Decode URL components exactly once.
        let (scheme, rest) = raw.split_once("://")?;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if !scheme.eq_ignore_ascii_case("https")
            || authority.is_empty()
            || authority.trim() != authority
            || authority.contains(['@', '%'])
            || authority.ends_with(':')
            || raw.contains(['\\', '?', '#'])
            || raw.chars().any(char::is_control)
        {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        // The public authority goes directly into a Markdown destination.
        // Accept DNS/IDNA names and IP literals, not delimiter characters.
        let host = url.host_str()?;
        if url.port() == Some(0)
            || !host.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'[' | b']' | b':')
            })
        {
            return None;
        }
        let mut encoded = String::new();
        for part in path.split_terminator('/') {
            let part = crate::export::percent_decode_path(part);
            if !safe_segment(&part) {
                return None;
            }
            encoded.push('/');
            encoded.push_str(&encode_path(&part));
        }
        Some(Self {
            authority: url[Position::BeforeHost..Position::AfterPort].to_owned(),
            path: encoded,
        })
    }
}

struct Destination {
    endpoint: Base,
    public: Base,
    prefix: String,
}

/// OSS signs with the region ID. Some financial regions use a different
/// label for the public endpoint, even for virtual-hosted requests.
/// https://help.aliyun.com/zh/oss/user-guide/regions-and-endpoints
fn oss_endpoint_region(region: &str) -> &str {
    match region {
        "cn-hangzhou-finance" => "cn-hzfinance",
        "cn-shanghai-finance-1" => "cn-shanghai-finance-1-pub",
        "cn-shenzhen-finance-1" => "cn-szfinance",
        "cn-beijing-finance-1" => "cn-beijing-finance-1-pub",
        _ => region,
    }
}

impl Destination {
    fn object_key(&self, name: &str) -> String {
        if self.prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.prefix)
        }
    }

    fn public_url(&self, key: &str) -> String {
        format!(
            "https://{}{}/{key}",
            self.public.authority, self.public.path
        )
    }

    fn parse(settings: &S3Settings, english: bool) -> Result<Self, String> {
        let bucket = settings.bucket.as_str();
        let cloud = settings.provider != StorageProvider::S3;
        let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        if !(3..=63).contains(&bucket.len())
            || (cloud && bucket.contains('.'))
            || !bucket.split('.').all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.bytes().all(|b| valid(b) || b == b'-')
            })
            || bucket.parse::<std::net::Ipv4Addr>().is_ok()
        {
            return Err(message(
                english,
                "Enter a valid bucket name for this provider.",
                "请填写符合所选服务命名规则的存储桶名。",
            ));
        }
        if settings.provider == StorageProvider::TencentCos
            && !bucket.rsplit_once('-').is_some_and(|(name, appid)| {
                !name.is_empty()
                    && !name.ends_with('-')
                    && appid.bytes().all(|b| b.is_ascii_digit())
            })
        {
            return Err(message(
                english,
                "Include the numeric APPID in the COS bucket name.",
                "请填写含数字 APPID 的完整 COS 存储桶名。",
            ));
        }
        let region = &settings.region;
        if region.is_empty()
            || region.len() > 64
            || region.starts_with('-')
            || region.ends_with('-')
            || !region.bytes().all(|b| valid(b) || b == b'-')
            || (cloud
                && (region.len() > 59
                    || region.contains("--")
                    || !region.split_once('-').is_some_and(|(area, location)| {
                        area.len() == 2
                            && area.bytes().all(|b| b.is_ascii_lowercase())
                            && location.starts_with(|c: char| c.is_ascii_lowercase())
                    })))
        {
            let example = match settings.provider {
                StorageProvider::S3 => "auto",
                StorageProvider::TencentCos => "ap-guangzhou",
                StorageProvider::AliyunOss => "cn-hangzhou",
            };
            return Err(if english {
                format!("Enter the bucket region, for example {example}.")
            } else {
                format!("请填写存储桶所在地域，例如 {example}。")
            });
        }
        // A saved custom endpoint is never used for provider-specific credentials.
        let endpoint = match settings.provider {
            StorageProvider::S3 => {
                let base = Base::parse(&settings.endpoint).ok_or_else(|| {
                    message(
                        english,
                        "Enter an HTTPS S3 endpoint without credentials, query or fragment.",
                        "请填写 HTTPS 存储端点，不要包含凭据、查询参数或片段。",
                    )
                })?;
                if base.path.rsplit('/').next() == Some(bucket) {
                    return Err(message(
                        english,
                        "Remove the bucket name from the S3 endpoint.",
                        "请从存储端点移除桶名，在存储桶字段填写一次即可。",
                    ));
                }
                base
            }
            StorageProvider::TencentCos => Base {
                authority: format!("{bucket}.cos.{region}.myqcloud.com"),
                path: String::new(),
            },
            StorageProvider::AliyunOss => Base {
                authority: format!("{bucket}.oss-{}.aliyuncs.com", oss_endpoint_region(region)),
                path: String::new(),
            },
        };
        let public = if cloud && settings.public_base_url.is_empty() {
            endpoint.clone()
        } else {
            Base::parse(&settings.public_base_url).ok_or_else(|| {
                message(
                    english,
                    "Enter the public HTTPS address for the bucket, without credentials, query or fragment.",
                    "请填写存储桶的 HTTPS 公开访问地址，不要包含凭据、查询参数或片段。",
                )
            })?
        };
        let prefix = &settings.prefix;
        // Reserve a separator, a 64-digit object name and the longest extension.
        if prefix.trim_end_matches('/').len() + 1 + 64 + 5 > 1024
            || !prefix.split_terminator('/').all(safe_segment)
        {
            return Err(message(
                english,
                "Use a relative folder prefix without empty or parent path segments.",
                "请使用相对目录前缀，不要包含空路径段、上级目录或特殊路径符号。",
            ));
        }
        Ok(Self {
            endpoint,
            public,
            prefix: encode_path(prefix.trim_end_matches('/')),
        })
    }
}

pub(crate) fn validate(settings: &S3Settings, english: bool) -> Result<(), String> {
    Destination::parse(settings, english).map(|_| ())
}

/// Preview the same URL layout the upload will use, without credentials or I/O.
pub(crate) fn preview_url(settings: &S3Settings) -> Option<String> {
    let dest = Destination::parse(settings, false).ok()?;
    Some(dest.public_url(&dest.object_key("photo.png")))
}

pub(crate) fn validate_credentials(
    access: &str,
    secret: &str,
    english: bool,
) -> Result<(), String> {
    if access.is_empty()
        || !access
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        || secret.trim().is_empty()
        || secret.chars().any(char::is_control)
    {
        return Err(message(
            english,
            "Check both storage keys.",
            "请检查两项存储服务密钥。",
        ));
    }
    Ok(())
}

fn hmac(key: &[u8], data: &str) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, data.as_bytes())
        .as_ref()
        .try_into()
        .expect("SHA-256 is 32 bytes")
}

/// The same sorted lowercase header pairs are signed and sent on the wire.
fn authorization(
    access: &str,
    secret: &str,
    settings: &S3Settings,
    path: &str,
    headers: &[(&str, &str)],
    timestamp: &str,
    digest: &str,
) -> String {
    authorization_method(
        "PUT", access, secret, settings, path, headers, timestamp, digest,
    )
}

#[allow(clippy::too_many_arguments)]
fn authorization_method(
    method: &str,
    access: &str,
    secret: &str,
    settings: &S3Settings,
    path: &str,
    headers: &[(&str, &str)],
    timestamp: &str,
    digest: &str,
) -> String {
    // OSS V4 includes the bucket in the canonical resource even though it
    // appears only in the hostname on the wire. Its mandatory headers are
    // canonicalized but only optional headers go in AdditionalHeaders.
    // https://help.aliyun.com/zh/oss/developer-reference/recommend-to-use-signature-version-4
    let oss = settings.provider == StorageProvider::AliyunOss;
    let (algorithm, key_prefix, service, terminator) = if oss {
        ("OSS4-HMAC-SHA256", "aliyun_v4", "oss", "aliyun_v4_request")
    } else {
        ("AWS4-HMAC-SHA256", "AWS4", "s3", "aws4_request")
    };
    let mut canonical = if oss {
        format!("{method}\n/{}{path}\n\n", settings.bucket)
    } else {
        format!("{method}\n{path}\n\n")
    };
    let mut names = String::new();
    for &(name, value) in headers {
        writeln!(canonical, "{name}:{value}").unwrap();
        if oss && (name.starts_with("x-oss-") || matches!(name, "content-type" | "content-md5")) {
            continue;
        }
        if !names.is_empty() {
            names.push(';');
        }
        names.push_str(name);
    }
    write!(canonical, "\n{names}\n{digest}").unwrap();
    let date = &timestamp[..8];
    let region = &settings.region;
    let scope = format!("{date}/{region}/{service}/{terminator}");
    let hash = hex::encode(Sha256::digest(canonical.as_bytes()));
    let to_sign = format!("{algorithm}\n{timestamp}\n{scope}\n{hash}");
    let day_key = hmac(format!("{key_prefix}{secret}").as_bytes(), date);
    let region_key = hmac(&day_key, region);
    let signing_key = hmac(&hmac(&region_key, service), terminator);
    let signature = hex::encode(hmac(&signing_key, &to_sign));
    if oss {
        format!(
            "{algorithm} Credential={access}/{scope}, AdditionalHeaders={names}, Signature={signature}"
        )
    } else {
        format!(
            "{algorithm} Credential={access}/{scope},SignedHeaders={names},Signature={signature}"
        )
    }
}

pub(crate) fn upload(
    settings: &S3Settings,
    access_key: &str,
    secret_key: &str,
    payload: &ImagePayload,
    english: bool,
) -> Result<String, String> {
    upload_with(
        settings,
        access_key,
        secret_key,
        payload,
        english,
        |request| {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(60)))
                .timeout_connect(Some(Duration::from_secs(10)))
                .max_response_header_size(32 * 1024)
                .build()
                .into();
            // PUT has no useful response body. Do not read or display server text.
            agent.run(request).map(|response| response.status())
        },
    )
}

/// Use only the numeric status, never a remote reason phrase, XML error or URL.
fn status_error(code: u16, english: bool) -> String {
    let (en, zh) = match code {
        300..=399 => (
            "Upload redirect blocked. Check the bucket region and endpoint.",
            "已阻止上传重定向，请核对存储桶地域和端点。",
        ),
        400 => (
            "Check the upload endpoint, region and system clock.",
            "请核对上传端点、地域和系统时间。",
        ),
        401 | 403 => (
            "Check the keys, PutObject permission and system clock.",
            "请检查密钥、PutObject 写入权限和系统时间。",
        ),
        404 => (
            "Check the bucket name, region and upload endpoint.",
            "请核对存储桶名称、地域和上传端点。",
        ),
        408 | 504 => (
            "Upload timed out. Check the bucket before retrying.",
            "上传超时，请先确认存储桶中是否已有图片，再决定是否重试。",
        ),
        409 | 412 => (
            "Write conflict. Retry to use a new object name.",
            "写入冲突，请重试以生成新的文件名。",
        ),
        413 => (
            "The server rejected the file size. Compress the image and retry.",
            "超出服务端大小限制，请压缩图片后重试。",
        ),
        429 => (
            "Too many uploads. Wait a moment before retrying.",
            "上传请求过多，请稍后重试。",
        ),
        500..=599 => (
            "Storage service error. Retry later or save locally.",
            "存储服务异常，请稍后重试或改用本地保存。",
        ),
        _ => (
            "Upload failed. Check the storage settings and retry.",
            "上传失败，请检查存储设置后重试。",
        ),
    };
    format!("HTTP {code} · {}", if english { en } else { zh })
}

fn transport_error(error: &ureq::Error, english: bool) -> String {
    use ureq::Error;
    let timeout = matches!(error, Error::Timeout(_))
        || matches!(error, Error::Io(e) if e.kind() == std::io::ErrorKind::TimedOut);
    if timeout {
        return message(
            english,
            "Upload timed out. Check the network and bucket before retrying.",
            "上传超时，请检查网络并确认存储桶中是否已有图片后再重试。",
        );
    }
    match error {
        Error::StatusCode(code) => status_error(*code, english),
        Error::HostNotFound => message(
            english,
            "Storage host not found. Check the region, endpoint and DNS.",
            "无法解析存储域名，请检查地域、端点和 DNS。",
        ),
        Error::Tls(_) | Error::Rustls(_) => message(
            english,
            "Secure connection failed. Check the endpoint certificate and system clock.",
            "安全连接失败，请检查端点证书和系统时间。",
        ),
        _ => message(
            english,
            "Could not upload the image. Check the network and HTTPS endpoint.",
            "图片上传失败，请检查网络和 HTTPS 存储端点。",
        ),
    }
}

fn upload_with(
    settings: &S3Settings,
    access_key: &str,
    secret_key: &str,
    payload: &ImagePayload,
    english: bool,
    send: impl FnOnce(Request<&[u8]>) -> Result<StatusCode, ureq::Error>,
) -> Result<String, String> {
    let dest = Destination::parse(settings, english)?;
    validate_credentials(access_key, secret_key, english)?;
    if payload.bytes.len() > MAX_IMAGE_BYTES {
        let mib = MAX_IMAGE_BYTES / (1024 * 1024);
        return Err(if english {
            format!("Compress the image to {mib} MiB or less, or save it locally.")
        } else {
            format!("请将图片压缩至 {mib} MiB 以内，或改用本地保存。")
        });
    }
    if MediaFormat::sniff(&payload.bytes, None) != Some(payload.format) {
        return Err(message(
            english,
            "Cannot read the image. Try exporting it as PNG or JPEG.",
            "无法识别图片，请尝试导出为 PNG 或 JPEG 后再上传。",
        ));
    }
    let mime = match payload.format {
        MediaFormat::Png => "image/png",
        MediaFormat::Jpeg => "image/jpeg",
        MediaFormat::Webp => "image/webp",
        MediaFormat::Gif => "image/gif",
        MediaFormat::Svg => "image/svg+xml",
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = chrono::Utc::now();
    let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let digest = hex::encode(Sha256::digest(&payload.bytes));
    // Same image dropped twice should get distinct URLs, even on coarse clocks.
    // The signed conditional write also prevents replacing an existing object.
    let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
    let seed = format!("{now:?}:{}:{nonce}:{digest}", std::process::id());
    let name = hex::encode(Sha256::digest(seed.as_bytes()));
    let key = dest.object_key(&format!("{name}.{}", payload.format.extension()));
    let host = dest.endpoint.authority.as_str();
    let path = match settings.provider {
        StorageProvider::S3 => format!("{}/{}/{key}", dest.endpoint.path, settings.bucket),
        StorageProvider::TencentCos | StorageProvider::AliyunOss => format!("/{key}"),
    };
    let digest = if settings.provider == StorageProvider::AliyunOss {
        "UNSIGNED-PAYLOAD"
    } else {
        digest.as_str()
    };
    let date = timestamp.as_str();
    let headers = match settings.provider {
        StorageProvider::S3 => [
            ("content-type", mime),
            ("host", host),
            ("if-none-match", "*"),
            ("x-amz-content-sha256", digest),
            ("x-amz-date", date),
        ],
        StorageProvider::TencentCos => [
            ("content-type", mime),
            ("host", host),
            ("x-amz-content-sha256", digest),
            ("x-amz-date", date),
            ("x-cos-forbid-overwrite", "true"),
        ],
        StorageProvider::AliyunOss => [
            ("content-type", mime),
            ("host", host),
            ("x-oss-content-sha256", digest),
            ("x-oss-date", date),
            ("x-oss-forbid-overwrite", "true"),
        ],
    };
    let auth = authorization(
        access_key, secret_key, settings, &path, &headers, &timestamp, digest,
    );
    let bad_request = || {
        message(
            english,
            "Check the image upload settings.",
            "请检查图片上传设置。",
        )
    };
    let mut auth = HeaderValue::from_str(&auth).map_err(|_| bad_request())?;
    auth.set_sensitive(true);
    let mut request = Request::put(format!("https://{host}{path}"));
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let request = request
        .header("authorization", auth)
        .body(payload.bytes.as_slice())
        .map_err(|_| bad_request())?;
    let status = send(request).map_err(|err| transport_error(&err, english))?;
    if !status.is_success() {
        return Err(status_error(status.as_u16(), english));
    }
    Ok(dest.public_url(&key))
}

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

pub(crate) fn test_connection(
    settings: &S3Settings,
    access_key: &str,
    secret_key: &str,
    english: bool,
) -> Result<String, String> {
    test_connection_with(settings, access_key, secret_key, english, |request| {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .max_response_header_size(32 * 1024)
            .build()
            .into();
        agent.run(request).map(|response| response.status())
    })
}

fn test_connection_with(
    settings: &S3Settings,
    access_key: &str,
    secret_key: &str,
    english: bool,
    send: impl FnOnce(Request<()>) -> Result<StatusCode, ureq::Error>,
) -> Result<String, String> {
    let dest = Destination::parse(settings, english)?;
    validate_credentials(access_key, secret_key, english)?;
    let now = chrono::Utc::now();
    let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let host = dest.endpoint.authority.as_str();
    let path = match settings.provider {
        StorageProvider::S3 => format!("{}/{}/", dest.endpoint.path, settings.bucket),
        StorageProvider::TencentCos | StorageProvider::AliyunOss => "/".to_owned(),
    };
    let digest = if settings.provider == StorageProvider::AliyunOss {
        "UNSIGNED-PAYLOAD"
    } else {
        EMPTY_SHA256
    };
    let date = timestamp.as_str();
    let headers = match settings.provider {
        StorageProvider::S3 | StorageProvider::TencentCos => [
            ("host", host),
            ("x-amz-content-sha256", digest),
            ("x-amz-date", date),
        ],
        StorageProvider::AliyunOss => [
            ("host", host),
            ("x-oss-content-sha256", digest),
            ("x-oss-date", date),
        ],
    };
    let auth = authorization_method(
        "HEAD", access_key, secret_key, settings, &path, &headers, date, digest,
    );
    let bad_request = || {
        message(
            english,
            "Check the storage endpoint and bucket settings.",
            "请检查存储端点和存储桶配置。",
        )
    };
    let mut auth = HeaderValue::from_str(&auth).map_err(|_| bad_request())?;
    auth.set_sensitive(true);
    let mut request = Request::head(format!("https://{host}{path}"));
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let request = request
        .header("authorization", auth)
        .body(())
        .map_err(|_| bad_request())?;
    let status = send(request).map_err(|err| transport_error(&err, english))?;
    if !status.is_success() {
        return Err(status_error(status.as_u16(), english));
    }
    Ok(message(
        english,
        "Connection succeeded. Storage bucket and credentials are valid.",
        "连接测试成功：存储桶与密钥可正常访问。",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> S3Settings {
        S3Settings {
            provider: StorageProvider::S3,
            endpoint: "https://storage.example.org:9443/s3%20gateway/".into(),
            bucket: "photos".into(),
            region: "auto".into(),
            prefix: "图/field notes+1/".into(),
            public_base_url: "https://cdn.example.org/shared/".into(),
        }
    }

    fn sample() -> ImagePayload {
        ImagePayload {
            bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
            format: MediaFormat::Png,
            alt: "private-caption".into(),
            original_name: Some("private-file.png".into()),
        }
    }

    #[test]
    fn preview_uses_the_uploaded_key_layout_and_public_address() {
        let mut config = settings();
        assert_eq!(
            preview_url(&config).as_deref(),
            Some("https://cdn.example.org/shared/%E5%9B%BE/field%20notes%2B1/photo.png")
        );
        config.public_base_url.clear();
        assert!(preview_url(&config).is_none());
        config.prefix.clear();
        config.provider = StorageProvider::TencentCos;
        config.bucket = "photos-1250000000".into();
        config.region = "ap-guangzhou".into();
        assert_eq!(
            preview_url(&config).as_deref(),
            Some("https://photos-1250000000.cos.ap-guangzhou.myqcloud.com/photo.png")
        );
        config.provider = StorageProvider::AliyunOss;
        config.bucket = "photos".into();
        config.region = "cn-hangzhou".into();
        config.prefix = "images/".into();
        assert_eq!(
            preview_url(&config).as_deref(),
            Some("https://photos.oss-cn-hangzhou.aliyuncs.com/images/photo.png")
        );
        config.prefix = "../unsafe".into();
        assert!(preview_url(&config).is_none());
    }

    #[test]
    fn financial_oss_regions_use_the_public_endpoint_but_sign_with_the_region_id() {
        for (region, label) in [
            ("cn-hangzhou-finance", "cn-hzfinance"),
            ("cn-shanghai-finance-1", "cn-shanghai-finance-1-pub"),
            ("cn-shenzhen-finance-1", "cn-szfinance"),
            ("cn-beijing-finance-1", "cn-beijing-finance-1-pub"),
            ("ap-southeast-1", "ap-southeast-1"),
        ] {
            let config = S3Settings {
                provider: StorageProvider::AliyunOss,
                region: region.into(),
                bucket: "photos".into(),
                ..Default::default()
            };
            let host = format!("photos.oss-{label}.aliyuncs.com");
            let url = upload_with(&config, "access", "secret", &sample(), true, |req| {
                assert_eq!(req.uri().host(), Some(host.as_str()));
                let auth = req.headers()["authorization"].to_str().unwrap();
                assert!(auth.contains(&format!("/{region}/oss/aliyun_v4_request,")));
                Ok(StatusCode::OK)
            })
            .unwrap();
            assert!(url.starts_with(&format!("https://{host}/images/")));
            assert_eq!(
                preview_url(&config).unwrap(),
                format!("https://{host}/images/photo.png")
            );
        }
    }

    #[test]
    fn matches_aws_published_put_object_signature() {
        // Public AWS example credentials and expected result from the PUT Object example.
        // https://docs.aws.amazon.com/AmazonS3/latest/developerguide/sig-v4-header-based-auth.html
        let digest = "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072";
        let timestamp = "20130524T000000Z";
        let headers = [
            ("date", "Fri, 24 May 2013 00:00:00 GMT"),
            ("host", "examplebucket.s3.amazonaws.com"),
            ("x-amz-content-sha256", digest),
            ("x-amz-date", timestamp),
            ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
        ];
        let auth = authorization(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            &S3Settings {
                region: "us-east-1".into(),
                ..settings()
            },
            &encode_path("/test$file.text"),
            &headers,
            timestamp,
            digest,
        );
        assert_eq!(
            auth,
            concat!(
                "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,",
                "SignedHeaders=date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class,",
                "Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
            )
        );
    }

    #[test]
    fn native_oss_v4_signs_bucket_and_key_with_only_host_as_additional_header() {
        // Independently calculated with Python hashlib/hmac for these test-only keys.
        let timestamp = "20250411T064124Z";
        let config = S3Settings {
            provider: StorageProvider::AliyunOss,
            region: "cn-hangzhou".into(),
            ..settings()
        };
        let auth = authorization(
            "test-access",
            "test-secret",
            &config,
            &encode_path("/图/a b.png"),
            &[
                ("content-type", "image/png"),
                ("host", "photos.oss-cn-hangzhou.aliyuncs.com"),
                ("x-oss-content-sha256", "UNSIGNED-PAYLOAD"),
                ("x-oss-date", timestamp),
                ("x-oss-forbid-overwrite", "true"),
            ],
            timestamp,
            "UNSIGNED-PAYLOAD",
        );
        assert_eq!(
            auth,
            concat!(
                "OSS4-HMAC-SHA256 Credential=test-access/20250411/cn-hangzhou/oss/aliyun_v4_request, ",
                "AdditionalHeaders=host, Signature=9520f9d608ab451d7a10b7bc834cafef8da58acb5b65d8b6e7e32deed8ed8333"
            )
        );
    }

    #[test]
    fn cloud_uploads_ignore_custom_endpoints_and_never_send_credentials_to_the_cdn() {
        for (provider, region, bucket, host) in [
            (
                StorageProvider::TencentCos,
                "ap-guangzhou",
                "photos-1250000000",
                "photos-1250000000.cos.ap-guangzhou.myqcloud.com",
            ),
            (
                StorageProvider::AliyunOss,
                "cn-hangzhou",
                "photos",
                "photos.oss-cn-hangzhou.aliyuncs.com",
            ),
        ] {
            for public in ["", "https://cdn.example.org/root/"] {
                let config = S3Settings {
                    provider,
                    region: region.into(),
                    bucket: bucket.into(),
                    endpoint: "http://ignored.invalid/not-s3".into(),
                    public_base_url: public.into(),
                    ..settings()
                };
                let mut expected = String::new();
                let url = upload_with(&config, "access", "secret", &sample(), true, |req| {
                    let headers = req.headers();
                    let auth = headers["authorization"].to_str().unwrap();
                    assert_eq!(headers["host"], host);
                    assert_eq!(req.uri().host(), Some(host));
                    assert_eq!(req.uri().scheme_str(), Some("https"));
                    let path = req.uri().path();
                    assert!(path.starts_with("/%E5%9B%BE/field%20notes%2B1/"));
                    assert!(!headers.contains_key("if-none-match"));
                    if provider == StorageProvider::TencentCos {
                        assert_eq!(headers["x-cos-forbid-overwrite"], "true");
                        assert_eq!(headers["x-amz-content-sha256"].as_bytes().len(), 64);
                        assert!(auth.starts_with("AWS4-HMAC-SHA256 "));
                        assert!(auth.contains("/ap-guangzhou/s3/aws4_request,"));
                        assert!(auth.contains(";x-cos-forbid-overwrite,"));
                    } else {
                        assert_eq!(headers["x-oss-forbid-overwrite"], "true");
                        assert_eq!(headers["x-oss-content-sha256"], "UNSIGNED-PAYLOAD");
                        assert!(!headers.contains_key("x-amz-date"));
                        assert!(auth.starts_with("OSS4-HMAC-SHA256 "));
                        assert!(auth.contains("/cn-hangzhou/oss/aliyun_v4_request,"));
                    }
                    expected = if public.is_empty() {
                        format!("https://{host}{path}")
                    } else {
                        format!("https://cdn.example.org/root{path}")
                    };
                    Ok(StatusCode::OK)
                })
                .unwrap();
                assert_eq!(url, expected);
            }
        }
    }

    #[test]
    fn cloud_settings_require_region_and_provider_bucket_syntax() {
        for provider in [StorageProvider::TencentCos, StorageProvider::AliyunOss] {
            let config = S3Settings {
                provider,
                bucket: "photos-1250000000".into(),
                region: "ap-guangzhou".into(),
                ..Default::default()
            };
            assert!(validate(&config, true).is_ok());
            for region in [
                "auto",
                "",
                "cn.x",
                "cn--x",
                "cn-",
                "oss-cn-hangzhou",
                "ap-guangzhou:443",
                "ap-foo/",
            ] {
                assert!(
                    validate(
                        &S3Settings {
                            region: region.into(),
                            ..config.clone()
                        },
                        false
                    )
                    .is_err()
                );
            }
            for bucket in ["bad.photos-123", "photos@x-123", "Bad-123", "-photos-123"] {
                assert!(
                    validate(
                        &S3Settings {
                            bucket: bucket.into(),
                            ..config.clone()
                        },
                        true
                    )
                    .is_err()
                );
            }
            let bad_public = S3Settings {
                public_base_url: "http://cdn.example.org".into(),
                ..config
            };
            assert!(validate(&bad_public, true).is_err());
        }
        for bucket in ["photos", "photos-appid", "photos-123x", "photos--123"] {
            let config = S3Settings {
                provider: StorageProvider::TencentCos,
                bucket: bucket.into(),
                region: "ap-guangzhou".into(),
                ..Default::default()
            };
            assert!(validate(&config, true).is_err());
        }
    }

    #[test]
    fn signed_upload_and_public_link_use_the_same_encoded_key() {
        let image = sample();
        let mut keys = std::collections::HashSet::new();
        for _ in 0..2 {
            let mut key = String::new();
            let url = upload_with(&settings(), "access", "secret", &image, true, |request| {
                assert_eq!(request.method(), "PUT");
                assert_eq!(request.uri().scheme_str(), Some("https"));
                assert_eq!(
                    request.uri().authority().unwrap().as_str(),
                    "storage.example.org:9443"
                );
                assert!(request.uri().query().is_none());
                key = request
                    .uri()
                    .path()
                    .strip_prefix("/s3%20gateway/photos/")
                    .unwrap()
                    .into();
                assert!(key.starts_with("%E5%9B%BE/field%20notes%2B1/"));
                assert!(key.ends_with(".png"));
                assert!(!key.contains("private"));
                assert!(keys.insert(key.clone()));
                let headers = request.headers();
                assert_eq!(headers["host"], "storage.example.org:9443");
                assert_eq!(headers["if-none-match"], "*");
                assert_eq!(headers["content-type"], "image/png");
                assert_eq!(
                    headers["x-amz-content-sha256"],
                    "4c4b6a3be1314ab86138bef4314dde022e600960d8689a2c8f8631802d20dab6"
                );
                assert!(headers["authorization"].is_sensitive());
                let auth = headers["authorization"].to_str().unwrap();
                assert!(auth.contains("/auto/s3/aws4_request"));
                assert!(auth.contains(
                    "SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date,"
                ));
                assert!(!auth.contains("secret"));
                assert_eq!(*request.body(), image.bytes.as_slice());
                Ok(StatusCode::OK)
            })
            .unwrap();
            assert_eq!(url, format!("https://cdn.example.org/shared/{key}"));
        }
    }

    #[test]
    fn bucket_root_uploads_work_without_an_object_prefix() {
        let config = S3Settings {
            endpoint: "https://[::1]:9000".into(),
            public_base_url: "https://files.example.org/photos".into(),
            region: "us-east-1".into(),
            prefix: String::new(),
            ..settings()
        };
        let url = upload_with(&config, "access", "secret", &sample(), true, |request| {
            assert_eq!(request.headers()["host"], "[::1]:9000");
            let key = request.uri().path().strip_prefix("/photos/").unwrap();
            assert!(!key.contains('/'));
            Ok(StatusCode::NO_CONTENT)
        })
        .unwrap();
        assert!(url.starts_with("https://files.example.org/photos/"));
        assert!(!url.contains("photos/photos"));
    }

    #[test]
    fn invalid_settings_never_reach_transport() {
        let reject = |config: S3Settings| {
            assert!(validate(&config, true).is_err());
            assert!(
                upload_with(&config, "access", "secret", &sample(), false, |_| {
                    panic!("invalid settings reached transport")
                })
                .is_err()
            );
        };
        for base in [
            "",
            "http://example.org",
            "https:///path",
            "https://user:pass@example.org",
            "https://@example.org",
            "https://example.org)",
            "https://example.org:0",
            "https://example.org:99999",
            "https://example.org?secret=1",
            "https://example.org/#section",
            "https://example.org/a/../b",
            "https://example.org/%2e%2e/other",
            "https://example.org/%2F",
            "https://example.org/%252E%252E",
            "https://example.org/a\\b",
            "https://example.org/a%0Ab",
        ] {
            reject(S3Settings {
                endpoint: base.into(),
                ..settings()
            });
            reject(S3Settings {
                public_base_url: base.into(),
                ..settings()
            });
        }
        reject(S3Settings {
            endpoint: "https://storage.example.org/photos/".into(),
            ..settings()
        });
        for bucket in ["", "a", "Upper", "a/b", "..", "a..b", "a-b-", "127.0.0.1"] {
            reject(S3Settings {
                bucket: bucket.into(),
                ..settings()
            });
        }
        for region in ["", "a/b", "a b", "\r\nnew-header"] {
            reject(S3Settings {
                region: region.into(),
                ..settings()
            });
        }
        for prefix in [
            "/abs", "a//b", "a/.", "a/../x", "%2e%2e", "x\\y", "a?b", "#", "a\nb",
        ] {
            reject(S3Settings {
                prefix: prefix.into(),
                ..settings()
            });
        }
        reject(S3Settings {
            prefix: "a".repeat(1024),
            ..settings()
        });
    }

    #[test]
    fn invalid_credentials_and_payloads_do_not_send_a_request() {
        let reject = |access: &str, secret: &str, image: &ImagePayload| {
            assert!(
                upload_with(&settings(), access, secret, image, true, |_| {
                    panic!("invalid credentials or image reached transport")
                })
                .is_err()
            );
        };
        let mut image = sample();
        reject("", "secret", &image);
        reject("access", "", &image);
        reject("access\r\nx: bad", "secret", &image);
        image.format = MediaFormat::Webp;
        reject("access", "secret", &image);
        image.bytes.clear();
        reject("access", "secret", &image);
    }

    #[test]
    fn oversized_images_are_rejected_before_sending_and_show_the_limit() {
        let mut image = sample();
        image.bytes.resize(MAX_IMAGE_BYTES + 1, 0);
        for english in [true, false] {
            let error = upload_with(&settings(), "access", "secret", &image, english, |_| {
                panic!("oversized image reached transport")
            })
            .unwrap_err();
            assert!(error.contains("20 MiB"));
            assert!(error.contains(if english { "locally" } else { "本地" }));
        }
    }

    #[test]
    fn failed_or_redirected_puts_never_return_a_public_link_or_server_text() {
        for (code, en, zh) in [
            (301, "redirect", "重定向"),
            (307, "region", "地域"),
            (400, "clock", "时间"),
            (403, "PutObject", "写入权限"),
            (404, "bucket", "存储桶"),
            (409, "conflict", "冲突"),
            (412, "new object", "文件名"),
            (413, "Compress", "压缩"),
            (429, "Wait", "稍后"),
            (500, "Retry", "重试"),
            (503, "locally", "本地"),
            (504, "timed out", "超时"),
        ] {
            for (english, hint) in [(true, en), (false, zh)] {
                let error =
                    upload_with(&settings(), "access", "secret", &sample(), english, |_| {
                        Ok(StatusCode::from_u16(code).unwrap())
                    })
                    .unwrap_err();
                assert!(error.contains(&format!("HTTP {code}")));
                assert!(error.contains(hint), "{error}");
            }
        }
        let error = upload_with(&settings(), "access", "secret", &sample(), false, |_| {
            Err(ureq::Error::BadUri("access secret private.png".into()))
        })
        .unwrap_err();
        assert!(!error.contains("access"));
        assert!(!error.contains("secret"));
        assert!(!error.contains("private"));
        let error = upload_with(&settings(), "access", "secret", &sample(), true, |_| {
            Err(ureq::Error::Timeout(ureq::Timeout::Global))
        })
        .unwrap_err();
        assert!(error.contains("timed out"));
        for err in [
            ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::TimedOut, "secret")),
            ureq::Error::Tls("secret"),
            ureq::Error::HostNotFound,
            ureq::Error::StatusCode(403),
        ] {
            let hint = transport_error(&err, false);
            assert!(!hint.contains("secret"));
            assert!(hint.contains("请"));
        }
    }

    #[test]
    fn test_connection_signs_head_request() {
        let mut seen_method = String::new();
        let ok = test_connection_with(&settings(), "access", "secret", true, |req| {
            seen_method = req.method().to_string();
            assert!(req.uri().to_string().ends_with("/photos/"));
            Ok(StatusCode::OK)
        });
        assert!(ok.is_ok());
        assert_eq!(seen_method, "HEAD");
        let denied = test_connection_with(&settings(), "access", "secret", true, |_| {
            Ok(StatusCode::FORBIDDEN)
        });
        assert!(denied.unwrap_err().contains("HTTP 403"));
    }
}
