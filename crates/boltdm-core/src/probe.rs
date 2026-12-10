use crate::types::{CoreError, ProbeResult};
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_DISPOSITION,
    CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, RequestBuilder, StatusCode};
use std::collections::HashMap;
use url::Url;

/// Attach safe custom headers (e.g. `Referer`, `Cookie`, `Authorization`, `User-Agent`)
/// while protecting transport-critical headers (`Range`, `Accept-Encoding`, `Host`).
pub fn apply_custom_headers(
    mut req: RequestBuilder,
    extra: &HashMap<String, String>,
) -> RequestBuilder {
    for (k, v) in extra {
        let key_trim = k.trim();
        let val_trim = v.trim();
        if key_trim.is_empty() || val_trim.is_empty() {
            continue;
        }
        let lower = key_trim.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "range" | "if-range" | "accept-encoding" | "content-length" | "connection"
        ) {
            continue;
        }
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(key_trim.as_bytes()),
            HeaderValue::from_str(val_trim),
        ) {
            req = req.header(name, value);
        }
    }
    req
}

/// Probe a URL to discover canonical redirect target, filename, total byte size,
/// range-request capability, and cache validators (ETag / Last-Modified).
pub async fn probe_url(client: &Client, raw_url: &str) -> Result<ProbeResult, CoreError> {
    probe_url_with_headers(client, raw_url, &HashMap::new()).await
}

/// Probe a URL with optional custom headers (`Referer`, `Cookie`, `Authorization`, etc.).
pub async fn probe_url_with_headers(
    client: &Client,
    raw_url: &str,
    extra_headers: &HashMap<String, String>,
) -> Result<ProbeResult, CoreError> {
    let trimmed = raw_url.trim();
    let parsed = Url::parse(trimmed).map_err(|e| CoreError::InvalidUrl(e.to_string()))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(CoreError::InvalidUrl(
            "Only http:// and https:// URLs are supported".to_string(),
        ));
    }

    let mut head_meta: Option<RawProbeMeta> = None;

    let head_req = apply_custom_headers(
        client
            .head(parsed.clone())
            .header(ACCEPT_ENCODING, "identity"),
        extra_headers,
    );
    if let Ok(resp) = head_req.send().await {
        if resp.status().is_success() {
            let meta = extract_meta(resp.url().as_str(), resp.headers(), resp.status());
            if meta.supports_range && meta.total_size.is_some() {
                return Ok(meta.into_result(trimmed));
            }
            head_meta = Some(meta);
        }
    }

    // Fallback or confirmation via GET Range: bytes=0-0 (widely supported by S3, R2, CDNs, GitHub).
    let get_req = apply_custom_headers(
        client
            .get(parsed)
            .header(ACCEPT_ENCODING, "identity")
            .header(RANGE, "bytes=0-0"),
        extra_headers,
    );
    let get_resp = get_req.send().await?;

    let status = get_resp.status();
    if !status.is_success() && status != StatusCode::PARTIAL_CONTENT {
        if let Some(meta) = head_meta {
            return Ok(meta.into_result(trimmed));
        }
        return Err(CoreError::HttpStatus(status.as_u16()));
    }

    let mut meta = extract_meta(get_resp.url().as_str(), get_resp.headers(), status);
    // Drop response immediately without downloading body.
    drop(get_resp);

    // Merge any missing metadata from HEAD if GET omitted it.
    if let Some(hm) = head_meta {
        if meta.total_size.is_none() {
            meta.total_size = hm.total_size;
        }
        if meta.filename_from_header.is_none() {
            meta.filename_from_header = hm.filename_from_header;
        }
        if meta.etag.is_none() {
            meta.etag = hm.etag;
        }
        if meta.last_modified.is_none() {
            meta.last_modified = hm.last_modified;
        }
        if meta.content_type.is_none() {
            meta.content_type = hm.content_type;
        }
    }

    Ok(meta.into_result(trimmed))
}

struct RawProbeMeta {
    final_url: String,
    filename_from_header: Option<String>,
    total_size: Option<u64>,
    supports_range: bool,
    etag: Option<String>,
    last_modified: Option<String>,
    content_type: Option<String>,
}

impl RawProbeMeta {
    fn into_result(self, original_url: &str) -> ProbeResult {
        let filename = self
            .filename_from_header
            .filter(|s| !s.trim().is_empty())
            .or_else(|| filename_from_url(&self.final_url))
            .or_else(|| filename_from_url(original_url))
            .unwrap_or_else(|| "download.bin".to_string());

        ProbeResult {
            original_url: original_url.to_string(),
            final_url: self.final_url,
            filename: sanitize_filename(&filename),
            total_size: self.total_size,
            supports_range: self.supports_range && self.total_size.is_some_and(|s| s > 0),
            etag: self.etag,
            last_modified: self.last_modified,
            content_type: self.content_type,
        }
    }
}

fn extract_meta(final_url: &str, headers: &HeaderMap, status: StatusCode) -> RawProbeMeta {
    let mut supports_range = headers
        .get(ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("bytes"));

    let mut total_size = None;

    if status == StatusCode::PARTIAL_CONTENT {
        supports_range = true;
        if let Some(cr) = headers.get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
            total_size = parse_content_range_total(cr);
        }
    }

    if total_size.is_none() && status != StatusCode::PARTIAL_CONTENT {
        total_size = headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());
    }

    let filename_from_header = headers
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition_filename);

    let etag = headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    let last_modified = headers
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    RawProbeMeta {
        final_url: final_url.to_string(),
        filename_from_header,
        total_size,
        supports_range,
        etag,
        last_modified,
        content_type,
    }
}

/// Parse total size from `Content-Range: bytes 0-0/12345`.
pub fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total_part) = header.split_once('/')?;
    let total_trimmed = total_part.trim();
    if total_trimmed == "*" {
        return None;
    }
    total_trimmed.parse::<u64>().ok()
}

/// Extract filename from `Content-Disposition`, prioritizing RFC 5987 `filename*=`.
pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    let mut fallback: Option<String> = None;

    for part in header.split(';').map(str::trim) {
        if let Some(rest) = strip_ascii_prefix_ignore_case(part, "filename*=") {
            // Format: charset'lang'percent-encoded-value
            let value = rest.trim_matches('"');
            if let Some(encoded) = value.splitn(3, '\'').nth(2) {
                let decoded = percent_decode(encoded);
                if !decoded.trim().is_empty() {
                    return Some(decoded);
                }
            }
        } else if let Some(rest) = strip_ascii_prefix_ignore_case(part, "filename=") {
            let value = rest.trim().trim_matches('"').trim_matches('\'');
            if !value.is_empty() {
                fallback = Some(percent_decode(value));
            }
        }
    }

    fallback
}

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn filename_from_url(raw_url: &str) -> Option<String> {
    let url = Url::parse(raw_url).ok()?;
    let seg = url.path_segments()?.rfind(|s| !s.is_empty())?;
    let decoded = percent_decode(seg);
    if decoded.trim().is_empty() {
        None
    } else {
        Some(decoded)
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Sanitize a filename to be safe on Windows, macOS, and Linux filesystems.
pub fn sanitize_filename(raw: &str) -> String {
    // Strip any path separators / traversal
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim();

    let mut cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();

    cleaned = cleaned.trim_matches([' ', '.']).to_string();

    if cleaned.is_empty() {
        return "download.bin".to_string();
    }

    // Avoid Windows reserved device names (CON, PRN, AUX, NUL, COM1-9, LPT1-9)
    let stem = cleaned.split('.').next().unwrap_or("");
    let upper = stem.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );

    if is_reserved {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc5987_and_standard_content_disposition() {
        assert_eq!(
            parse_content_disposition_filename(
                "attachment; filename=\"fallback.zip\"; filename*=UTF-8''my%20file%20%281%29.zip"
            ),
            Some("my file (1).zip".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"archive.tar.gz\""),
            Some("archive.tar.gz".to_string())
        );
    }

    #[test]
    fn parses_content_range_header() {
        assert_eq!(parse_content_range_total("bytes 0-0/1048576"), Some(1048576));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
    }

    #[test]
    fn sanitizes_windows_filenames() {
        assert_eq!(sanitize_filename("../../evil:name?.zip"), "evil_name_.zip");
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("   ...  "), "download.bin");
    }
}
