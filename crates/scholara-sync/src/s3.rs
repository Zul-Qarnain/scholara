//! S3-compatible object storage transport (issue #11).
//!
//! The group's hub is a bucket — AWS S3, Cloudflare R2, MinIO or any
//! S3-compatible store. The layout mirrors the other transports:
//! op batches under `<prefix>ops/<hlc>.jsonl`, attachment blobs under
//! `<prefix>blobs/<hash>.pdf`, deduplicated and hash-verified exactly
//! like WebDAV. Addressing is path-style
//! (`<endpoint>/<bucket>/<key>`), which R2 and MinIO accept and AWS
//! still serves.
//!
//! Requests are signed with AWS Signature Version 4, hand-written
//! over the `sha2` crate already in the tree: pulling in the AWS SDK
//! for four verbs (PUT/GET/HEAD/LIST) would dwarf this crate. Only
//! the headers we set are signed (`host`, `x-amz-content-sha256`,
//! `x-amz-date`, plus `x-amz-security-token` when present).
//!
//! Credentials come from the environment only — never settings
//! files, never the op log, never logs:
//! `SCHOLARA_S3_ACCESS_KEY_ID`/`AWS_ACCESS_KEY_ID`,
//! `SCHOLARA_S3_SECRET_ACCESS_KEY`/`AWS_SECRET_ACCESS_KEY` and
//! optionally `AWS_SESSION_TOKEN`. Endpoint, bucket, prefix and
//! region may come from `SCHOLARA_S3_ENDPOINT`, `SCHOLARA_S3_BUCKET`,
//! `SCHOLARA_S3_PREFIX`, `SCHOLARA_S3_REGION` (R2 wants region
//! `auto`) or from the caller.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use scholara_db::LibraryDb;
use scholara_models::{OpLogEntry, is_blob_hash};
use sha2::{Digest, Sha256};

use crate::SyncError;
use crate::transport::{
    BlobSyncReport, MAX_SYNC_BLOB_BYTES, Transport, batch_file_name, hash_file,
    head_content_length, is_loopback_url, ops_as_jsonl, parse_ops_jsonl, status_error,
    store_blob_bytes,
};

/// Where and how to reach the bucket. Keys are held in memory only
/// and are never logged or serialised.
#[derive(Clone)]
pub struct S3Config {
    /// e.g. `https://<account>.r2.cloudflarestorage.com` or
    /// `https://s3.us-east-1.amazonaws.com`.
    pub endpoint: String,
    pub bucket: String,
    /// Key prefix inside the bucket, e.g. `scholara/group`.
    /// Empty means the bucket root.
    pub prefix: String,
    /// Signing region: the bucket's AWS region, or `auto` for R2.
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("region", &self.region)
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl S3Config {
    /// Read the whole configuration from the environment.
    ///
    /// Missing pieces stay empty and are reported by name (never by
    /// value) when the transport is first used.
    #[must_use]
    pub fn from_env() -> Self {
        fn var(names: &[&str]) -> String {
            names
                .iter()
                .find_map(|n| std::env::var(n).ok().filter(|v| !v.trim().is_empty()))
                .unwrap_or_default()
                .trim()
                .to_owned()
        }
        Self {
            endpoint: var(&["SCHOLARA_S3_ENDPOINT"]),
            bucket: var(&["SCHOLARA_S3_BUCKET"]),
            prefix: var(&["SCHOLARA_S3_PREFIX"]),
            region: {
                let r = var(&["SCHOLARA_S3_REGION", "AWS_REGION", "AWS_DEFAULT_REGION"]);
                if r.is_empty() { "us-east-1".into() } else { r }
            },
            access_key_id: var(&["SCHOLARA_S3_ACCESS_KEY_ID", "AWS_ACCESS_KEY_ID"]),
            secret_access_key: var(&["SCHOLARA_S3_SECRET_ACCESS_KEY", "AWS_SECRET_ACCESS_KEY"]),
            session_token: {
                let t = var(&["SCHOLARA_S3_SESSION_TOKEN", "AWS_SESSION_TOKEN"]);
                if t.is_empty() { None } else { Some(t) }
            },
        }
    }

    /// Overlay caller-supplied non-secret fields (CLI `--remote`,
    /// daemon params) on top of the environment. Empty values keep
    /// the environment's. Keys are never overlaid from anywhere but
    /// the environment-shaped fields the caller already holds.
    #[must_use]
    pub fn with_overrides(
        mut self,
        endpoint: &str,
        bucket: &str,
        prefix: &str,
        region: &str,
    ) -> Self {
        if !endpoint.trim().is_empty() {
            self.endpoint = endpoint.trim().to_owned();
        }
        if !bucket.trim().is_empty() {
            self.bucket = bucket.trim().to_owned();
        }
        if !prefix.trim().is_empty() {
            self.prefix = prefix.trim().to_owned();
        }
        if !region.trim().is_empty() {
            self.region = region.trim().to_owned();
        }
        self
    }
}

/// An S3/R2 bucket as a group hub.
pub struct S3Transport {
    config: S3Config,
}

impl S3Transport {
    #[must_use]
    pub fn new(config: S3Config) -> Self {
        Self { config }
    }

    /// Test the connection: HEAD the bucket. Creates nothing.
    pub fn probe(&self) -> Result<(), SyncError> {
        let client = self.client()?;
        let resp = self.request(&client, "HEAD", "", &[], Vec::new())?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(status_error("HEAD bucket", resp))
        }
    }

    fn validate(&self) -> Result<(), SyncError> {
        let c = &self.config;
        let mut missing: Vec<&str> = Vec::new();
        if c.endpoint.is_empty() {
            missing.push("SCHOLARA_S3_ENDPOINT (or --remote)");
        }
        if c.bucket.is_empty() {
            missing.push("SCHOLARA_S3_BUCKET");
        }
        if c.access_key_id.is_empty() {
            missing.push("SCHOLARA_S3_ACCESS_KEY_ID/AWS_ACCESS_KEY_ID");
        }
        if c.secret_access_key.is_empty() {
            missing.push("SCHOLARA_S3_SECRET_ACCESS_KEY/AWS_SECRET_ACCESS_KEY");
        }
        if !missing.is_empty() {
            return Err(SyncError::Http(format!(
                "s3 transport is not configured: missing {}",
                missing.join(", ")
            )));
        }
        if c.bucket.contains('/') || c.bucket.contains(char::is_whitespace) {
            return Err(SyncError::Http(format!(
                "s3 bucket {:?} is not a bucket name",
                c.bucket
            )));
        }
        let endpoint = c.endpoint.trim_end_matches('/');
        let Some(scheme_end) = endpoint.find("://") else {
            return Err(SyncError::Http(format!(
                "s3 endpoint {endpoint:?} is not a URL (want https://<account>.r2.cloudflarestorage.com)"
            )));
        };
        if endpoint.contains('?') || endpoint.contains('#') || endpoint.contains('@') {
            return Err(SyncError::Http(
                "s3 endpoint must not carry credentials, a query or a fragment".into(),
            ));
        }
        let scheme = &endpoint[..scheme_end];
        if scheme != "https" && !(scheme == "http" && is_loopback_url(endpoint)) {
            return Err(SyncError::Http(format!(
                "s3 endpoint {endpoint:?} must use https (http is only allowed for localhost)"
            )));
        }
        Ok(())
    }

    fn client(&self) -> Result<reqwest::blocking::Client, SyncError> {
        self.validate()?;
        reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            // A redirect would invalidate the signature (host/path
            // change) and could downgrade https; S3 answers directly.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| SyncError::Http(e.to_string()))
    }

    /// `scheme://authority` and the optional base path of the endpoint.
    fn endpoint_parts(&self) -> (String, String, String) {
        let endpoint = self.config.endpoint.trim().trim_end_matches('/');
        match endpoint.find("://") {
            Some(i) => match endpoint[i + 3..].find('/') {
                Some(p) => (
                    endpoint[..i + 3 + p].to_owned(),
                    endpoint[i + 3..i + 3 + p].to_owned(),
                    endpoint[i + 3 + p..].to_owned(),
                ),
                None => (
                    endpoint.to_owned(),
                    endpoint[i + 3..].to_owned(),
                    String::new(),
                ),
            },
            None => (endpoint.to_owned(), String::new(), String::new()),
        }
    }

    /// Full object key for `relative` (`ops/x.jsonl`, `blobs/y.pdf`).
    fn key(&self, relative: &str) -> String {
        let prefix = self.config.prefix.trim().trim_matches('/');
        if prefix.is_empty() {
            relative.to_owned()
        } else {
            format!("{prefix}/{relative}")
        }
    }

    /// One signed request. `key` is the full object key (empty for
    /// bucket-level calls); `query` pairs are sorted and encoded for
    /// both the URL and the signature.
    fn request(
        &self,
        client: &reqwest::blocking::Client,
        method: &str,
        key: &str,
        query: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<reqwest::blocking::Response, SyncError> {
        self.request_with(client, method, key, query, body, &[])
    }

    fn request_with(
        &self,
        client: &reqwest::blocking::Client,
        method: &str,
        key: &str,
        query: &[(&str, &str)],
        body: Vec<u8>,
        extra_headers: &[(&str, &str)],
    ) -> Result<reqwest::blocking::Response, SyncError> {
        let (origin, host, base_path) = self.endpoint_parts();
        let canonical_uri = if key.is_empty() {
            format!("{base_path}/{}", encode_segment(&self.config.bucket))
        } else {
            format!(
                "{base_path}/{}/{}",
                encode_segment(&self.config.bucket),
                encode_path(key)
            )
        };
        let mut pairs: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (encode_segment(k), encode_segment(v)))
            .collect();
        pairs.sort();
        let canonical_query = pairs
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        let url = if canonical_query.is_empty() {
            format!("{origin}{canonical_uri}")
        } else {
            format!("{origin}{canonical_uri}?{canonical_query}")
        };
        let payload_hash = hex(&Sha256::digest(&body));
        let amz_date = amz_date_now();
        let authorization = authorization_header(
            method,
            &canonical_uri,
            &canonical_query,
            &host,
            &payload_hash,
            &amz_date,
            &self.config.region,
            &self.config.access_key_id,
            &self.config.secret_access_key,
            self.config.session_token.as_deref(),
        );
        let verb = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|e| SyncError::Http(e.to_string()))?;
        let mut req = client
            .request(verb, &url)
            .header("x-amz-content-sha256", &payload_hash)
            .header("x-amz-date", &amz_date)
            .header("Authorization", authorization);
        if let Some(token) = &self.config.session_token {
            req = req.header("x-amz-security-token", token);
        }
        for (name, value) in extra_headers {
            req = req.header(*name, *value);
        }
        req.body(body)
            .send()
            .map_err(|e| SyncError::Http(format!("{method} {url}: {e}")))
    }

    /// Stored length of `key`, or `None` when absent.
    fn head_len(
        &self,
        client: &reqwest::blocking::Client,
        key: &str,
    ) -> Result<Option<u64>, SyncError> {
        let resp = self.request(client, "HEAD", key, &[], Vec::new())?;
        match resp.status().as_u16() {
            200..=299 => Ok(head_content_length(&resp)),
            404 => Ok(None),
            _ => Err(status_error(&format!("HEAD {key}"), resp)),
        }
    }

    /// Create-only PUT (a peer that stored it first wins, 412).
    /// `Ok(true)` stored, `Ok(false)` already there.
    fn put_create_only(
        &self,
        client: &reqwest::blocking::Client,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<bool, SyncError> {
        let resp = self.request_with(
            client,
            "PUT",
            key,
            &[],
            body,
            &[("Content-Type", content_type), ("If-None-Match", "*")],
        )?;
        let status = resp.status();
        if status.is_success() {
            Ok(true)
        } else if status.as_u16() == 412 {
            Ok(false)
        } else {
            Err(status_error(&format!("PUT {key}"), resp))
        }
    }

    /// Every key under `prefix`, following LIST continuation tokens.
    fn list_keys(
        &self,
        client: &reqwest::blocking::Client,
        prefix: &str,
    ) -> Result<Vec<String>, SyncError> {
        let mut keys = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query: Vec<(&str, &str)> = vec![("list-type", "2"), ("prefix", prefix)];
            if let Some(t) = &token {
                query.push(("continuation-token", t));
            }
            let resp = self.request(client, "GET", "", &query, Vec::new())?;
            if !resp.status().is_success() {
                return Err(status_error("LIST bucket", resp));
            }
            let xml = resp
                .text()
                .map_err(|e| SyncError::Http(format!("LIST bucket body: {e}")))?;
            keys.extend(xml_values(&xml, "Key"));
            if xml_values(&xml, "IsTruncated").first().map(String::as_str) == Some("true") {
                token = xml_values(&xml, "NextContinuationToken").into_iter().next();
                if token.is_none() {
                    break;
                }
            } else {
                break;
            }
        }
        Ok(keys)
    }
}

impl Transport for S3Transport {
    fn name(&self) -> &'static str {
        "s3"
    }

    fn push(&self, ops: &[OpLogEntry]) -> Result<usize, SyncError> {
        if ops.is_empty() {
            return Ok(0);
        }
        let client = self.client()?;
        let key = self.key(&format!("ops/{}", batch_file_name(ops)));
        let body = ops_as_jsonl(ops)?.into_bytes();
        // Verified skip, like WebDAV: only a stored length matching
        // ours counts as already present.
        if self.head_len(&client, &key)? == Some(body.len() as u64) {
            return Ok(ops.len());
        }
        self.put_create_only(&client, &key, body, "application/x-ndjson")?;
        Ok(ops.len())
    }

    fn pull(&self) -> Result<Vec<OpLogEntry>, SyncError> {
        let client = self.client()?;
        let prefix = self.key("ops/");
        let mut ops = Vec::new();
        for key in self.list_keys(&client, &prefix)? {
            // Only batches inside this group's ops area are fetched;
            // a listing can never point us elsewhere in the bucket.
            if !key.starts_with(&prefix) || !key.ends_with(".jsonl") {
                continue;
            }
            let resp = self.request(&client, "GET", &key, &[], Vec::new())?;
            if resp.status().as_u16() == 404 {
                continue;
            }
            if !resp.status().is_success() {
                return Err(status_error(&format!("GET {key}"), resp));
            }
            let text = resp
                .text()
                .map_err(|e| SyncError::Http(format!("GET {key} body: {e}")))?;
            ops.extend(parse_ops_jsonl(&text, &key)?);
        }
        ops.sort_by(|a, b| a.hlc.cmp(&b.hlc));
        Ok(ops)
    }

    fn supports_blobs(&self) -> bool {
        true
    }

    fn push_blobs(&self, blobs: &[(String, PathBuf)]) -> Result<BlobSyncReport, SyncError> {
        let mut report = BlobSyncReport::default();
        if blobs.is_empty() {
            return Ok(report);
        }
        let client = self.client()?;
        let mut seen = HashSet::new();
        for (hash, src) in blobs {
            if !seen.insert(hash.clone()) {
                continue;
            }
            if !is_blob_hash(hash) {
                report.rejected += 1;
                continue;
            }
            let meta = match std::fs::metadata(src) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    report.missing += 1;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if meta.len() > MAX_SYNC_BLOB_BYTES {
                report.skipped_too_large += 1;
                continue;
            }
            let key = self.key(&format!("blobs/{hash}.pdf"));
            if self.head_len(&client, &key)? == Some(meta.len()) {
                report.already_present += 1;
                continue;
            }
            if hash_file(src)? != *hash {
                report.rejected += 1;
                continue;
            }
            let bytes = std::fs::read(src)?;
            if self.put_create_only(&client, &key, bytes.clone(), "application/pdf")? {
                report.bytes += bytes.len() as u64;
                report.transferred += 1;
                report.hashes.push(hash.clone());
            } else {
                report.already_present += 1;
            }
        }
        Ok(report)
    }

    fn pull_blobs(&self, wanted: &[String], dest_root: &Path) -> Result<BlobSyncReport, SyncError> {
        let mut report = BlobSyncReport::default();
        if wanted.is_empty() {
            return Ok(report);
        }
        let client = self.client()?;
        let mut seen = HashSet::new();
        for hash in wanted {
            if !seen.insert(hash.clone()) {
                continue;
            }
            if !is_blob_hash(hash) {
                report.rejected += 1;
                continue;
            }
            let dest = LibraryDb::blob_path(dest_root, hash);
            if dest.exists() {
                report.already_present += 1;
                continue;
            }
            let key = self.key(&format!("blobs/{hash}.pdf"));
            let resp = self.request(&client, "GET", &key, &[], Vec::new())?;
            if resp.status().as_u16() == 404 {
                report.missing += 1;
                continue;
            }
            if !resp.status().is_success() {
                return Err(status_error(&format!("GET {key}"), resp));
            }
            if resp
                .content_length()
                .is_some_and(|len| len > MAX_SYNC_BLOB_BYTES)
            {
                report.skipped_too_large += 1;
                continue;
            }
            let bytes = resp
                .bytes()
                .map_err(|e| SyncError::Http(format!("GET {key} body: {e}")))?;
            if bytes.len() as u64 > MAX_SYNC_BLOB_BYTES {
                report.skipped_too_large += 1;
                continue;
            }
            if blake3::hash(&bytes).to_hex().as_str() != hash.as_str() {
                report.rejected += 1;
                continue;
            }
            report.bytes += bytes.len() as u64;
            store_blob_bytes(&dest, &bytes)?;
            report.transferred += 1;
            report.hashes.push(hash.clone());
        }
        Ok(report)
    }
}

/// Values of `<tag>…</tag>` in a LIST response, entity-decoded.
/// The response is one we asked a bucket we configured for; a scan
/// is enough and keeps an XML parser out of this crate (the same
/// call the WebDAV PROPFIND parser makes).
fn xml_values(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let value = &rest[at + open.len()..];
        let Some(end) = value.find(&close) else { break };
        out.push(decode_entities(value[..end].trim()));
        rest = &value[end + close.len()..];
    }
    out
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// RFC 3986 unreserved characters stay; everything else is `%XX`.
/// SigV4 canonicalisation wants exactly this set.
fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// The `Authorization` header value for one request (SigV4).
#[allow(clippy::too_many_arguments)]
fn authorization_header(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    payload_hash: &str,
    amz_date: &str,
    region: &str,
    access_key_id: &str,
    secret_access_key: &str,
    session_token: Option<&str>,
) -> String {
    let mut canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
    let mut signed_headers = "host;x-amz-content-sha256;x-amz-date".to_owned();
    if let Some(token) = session_token {
        canonical_headers.push_str(&format!("x-amz-security-token:{token}\n"));
        signed_headers.push_str(";x-amz-security-token");
    }
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let date = &amz_date[..8];
    let scope = format!("{date}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(&Sha256::digest(canonical_request.as_bytes()))
    );
    let k_date = hmac_sha256(
        format!("AWS4{secret_access_key}").as_bytes(),
        date.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    )
}

/// `YYYYMMDDTHHMMSSZ` in UTC, from the system clock. The civil-date
/// conversion is the standard days-from-epoch algorithm; no date
/// crate is pulled in for one timestamp.
fn amz_date_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    amz_date(secs)
}

fn amz_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let day_secs = secs.rem_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        day_secs / 3600,
        (day_secs % 3600) / 60,
        day_secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{Item, ItemType};

    fn op(id: &str, title: &str) -> OpLogEntry {
        let mut item = Item::new(ItemType::JournalArticle, title, 1_700_000_000_000).unwrap();
        item.id = id.to_owned();
        OpLogEntry {
            hlc: format!("0000000000000000000{id}"),
            node_id: "node".into(),
            entity: "item".into(),
            entity_id: id.to_owned(),
            op: serde_json::json!({"title": title}),
            ts: 1_700_000_000_000,
        }
    }

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231 test case 1.
        let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex(&mac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn amz_date_converts_known_timestamps() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_700_000_000), "20231114T221320Z");
        // Leap day.
        assert_eq!(amz_date(1_709_164_800), "20240229T000000Z");
    }

    #[test]
    fn signature_matches_an_independent_computation() {
        // Expected value computed independently (Python hmac/hashlib)
        // from the SigV4 canonical request for these exact inputs.
        let payload_hash = hex(&Sha256::digest(b""));
        let auth = authorization_header(
            "GET",
            "/bucket/ops/a.jsonl",
            "",
            "example.r2.cloudflarestorage.com",
            &payload_hash,
            "20261230T000000Z",
            "auto",
            "AKIDEXAMPLE",
            "fake-secret",
            None,
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261230/auto/s3/aws4_request, \
             SignedHeaders=host;x-amz-content-sha256;x-amz-date, \
             Signature=37907196cf202abb71613d6c82960cbb70c788413352ada2c6052ca671bcd250"
        );
    }

    #[test]
    fn config_debug_never_shows_keys() {
        let config = S3Config {
            endpoint: "https://example.r2.cloudflarestorage.com".into(),
            bucket: "papers".into(),
            prefix: String::new(),
            region: "auto".into(),
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "fake-secret".into(),
            session_token: Some("fake-token".into()),
        };
        let debug = format!("{config:?}");
        assert!(!debug.contains("AKIDEXAMPLE"));
        assert!(!debug.contains("fake-secret"));
        assert!(!debug.contains("fake-token"));
    }

    /// In-memory S3-ish server: path-style PUT/GET/HEAD/LIST over a
    /// map, recording the Authorization header of every request.
    type S3Store = std::sync::Arc<std::sync::RwLock<std::collections::HashMap<String, Vec<u8>>>>;
    type AuthLog = std::sync::Arc<std::sync::RwLock<Vec<String>>>;

    async fn s3_mock(
        axum::extract::State((store, auths)): axum::extract::State<(S3Store, AuthLog)>,
        req: axum::extract::Request,
    ) -> axum::response::Response {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;

        let (parts, body) = req.into_parts();
        let path = parts.uri.path().to_owned();
        let query = parts.uri.query().unwrap_or("").to_owned();
        let method = parts.method.as_str().to_owned();
        if let Some(auth) = parts.headers.get("authorization") {
            auths
                .write()
                .unwrap()
                .push(auth.to_str().unwrap_or("").to_owned());
        }
        let if_none_match = parts.headers.contains_key("if-none-match");
        let bytes = axum::body::to_bytes(body, 1 << 20)
            .await
            .map(|b| b.to_vec())
            .unwrap_or_default();
        // Path-style: /<bucket>/<key>.
        let key = path
            .trim_start_matches('/')
            .split_once('/')
            .map(|(_, k)| k.to_owned())
            .unwrap_or_default();
        let mut files = store.write().unwrap();
        match method.as_str() {
            "PUT" => {
                if if_none_match && files.contains_key(&key) {
                    (StatusCode::PRECONDITION_FAILED, String::new()).into_response()
                } else {
                    files.insert(key, bytes);
                    (StatusCode::OK, String::new()).into_response()
                }
            }
            "HEAD" if key.is_empty() => (StatusCode::OK, Vec::new()).into_response(),
            "HEAD" => match files.get(&key) {
                Some(body) => axum::response::Response::builder()
                    .status(StatusCode::OK)
                    .header("content-length", body.len().to_string())
                    .body({
                        let (_tx, rx) =
                            tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(1);
                        axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(
                            rx,
                        ))
                    })
                    .unwrap(),
                None => (StatusCode::NOT_FOUND, Vec::new()).into_response(),
            },
            "GET" if query.contains("list-type=2") => {
                let prefix = query
                    .split('&')
                    .find_map(|p| p.strip_prefix("prefix="))
                    .unwrap_or("")
                    .replace("%2F", "/");
                let mut xml = String::from(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
                     <ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
                     <IsTruncated>false</IsTruncated>",
                );
                for k in files.keys() {
                    if k.starts_with(&prefix) {
                        xml.push_str(&format!("<Contents><Key>{k}</Key></Contents>"));
                    }
                }
                // A key outside the group prefix must be ignored by pull.
                xml.push_str("<Contents><Key>other/ops/evil.jsonl</Key></Contents>");
                xml.push_str("</ListBucketResult>");
                (StatusCode::OK, xml).into_response()
            }
            "GET" => match files.get(&key) {
                Some(body) => (StatusCode::OK, body.clone()).into_response(),
                None => (StatusCode::NOT_FOUND, Vec::new()).into_response(),
            },
            _ => (StatusCode::METHOD_NOT_ALLOWED, String::new()).into_response(),
        }
    }

    struct MockS3 {
        endpoint: String,
        store: S3Store,
        auths: AuthLog,
        server: tokio::task::JoinHandle<()>,
        _runtime: tokio::runtime::Runtime,
    }

    impl Drop for MockS3 {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    impl MockS3 {
        fn start() -> Self {
            let store: S3Store = Default::default();
            let auths: AuthLog = Default::default();
            let app = axum::Router::new()
                .fallback(axum::routing::any(s3_mock))
                .with_state((store.clone(), auths.clone()));
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let (endpoint, server) = runtime.block_on(async {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let server = tokio::spawn(async move {
                    axum::serve(listener, app).await.unwrap();
                });
                (format!("http://{addr}"), server)
            });
            Self {
                endpoint,
                store,
                auths,
                server,
                _runtime: runtime,
            }
        }

        fn transport(&self) -> S3Transport {
            S3Transport::new(S3Config {
                endpoint: self.endpoint.clone(),
                bucket: "papers".into(),
                prefix: "group".into(),
                region: "auto".into(),
                access_key_id: "AKIDEXAMPLE".into(),
                secret_access_key: "fake-secret".into(),
                session_token: None,
            })
        }
    }

    #[test]
    fn s3_round_trip_dedupe_blobs_and_corruption() {
        let mock = MockS3::start();
        let a = mock.transport();
        a.probe().unwrap();
        assert!(a.pull().unwrap().is_empty());

        let ops = vec![op("a", "One"), op("b", "Two")];
        assert_eq!(a.push(&ops).unwrap(), 2);
        let b = mock.transport();
        let pulled = b.pull().unwrap();
        assert_eq!(pulled.len(), 2);
        assert_eq!(pulled[0].entity_id, "a");

        // Re-push is a verified skip: still one object.
        assert_eq!(a.push(&ops).unwrap(), 2);
        assert_eq!(
            mock.store
                .read()
                .unwrap()
                .keys()
                .filter(|k| k.ends_with(".jsonl"))
                .count(),
            1
        );

        // Every request was SigV4-signed with the right scope, and
        // the secret never rode along.
        let auths = mock.auths.read().unwrap();
        assert!(!auths.is_empty());
        for auth in auths.iter() {
            assert!(
                auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/")
                    && auth.contains("/auto/s3/aws4_request")
                    && auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"),
                "bad Authorization: {auth}"
            );
            assert!(!auth.contains("fake-secret"));
        }
        drop(auths);

        // Blobs: upload once, dedupe, download identical, corrupt
        // stored bytes rejected, missing counted.
        let base = std::env::temp_dir().join(format!("scholara-s3-blobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pdf: &[u8] = b"%PDF-1.4 s3-carried fake paper";
        let hash = blake3::hash(pdf).to_hex().to_string();
        let src = LibraryDb::blob_path(&base.join("a-blobs"), &hash);
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, pdf).unwrap();
        assert!(a.supports_blobs());
        let up = a.push_blobs(&[(hash.clone(), src.clone())]).unwrap();
        assert_eq!(up.transferred, 1);
        let up2 = a.push_blobs(&[(hash.clone(), src)]).unwrap();
        assert_eq!(up2.transferred, 0);
        assert_eq!(up2.already_present, 1);

        let b_store = base.join("b-blobs");
        let down = b.pull_blobs(std::slice::from_ref(&hash), &b_store).unwrap();
        assert_eq!(down.transferred, 1);
        assert_eq!(
            std::fs::read(LibraryDb::blob_path(&b_store, &hash)).unwrap(),
            pdf
        );

        mock.store
            .write()
            .unwrap()
            .insert(format!("group/blobs/{hash}.pdf"), b"tampered".to_vec());
        let c_store = base.join("c-blobs");
        let bad = b.pull_blobs(std::slice::from_ref(&hash), &c_store).unwrap();
        assert_eq!(bad.rejected, 1);
        assert!(!LibraryDb::blob_path(&c_store, &hash).exists());
        let missing_hash = blake3::hash(b"absent").to_hex().to_string();
        let r = b.pull_blobs(&[missing_hash], &c_store).unwrap();
        assert_eq!(r.missing, 1);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn s3_refuses_plain_http_and_missing_config() {
        let mut config = S3Config {
            endpoint: "http://storage.example.com".into(),
            bucket: "papers".into(),
            prefix: String::new(),
            region: "auto".into(),
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "fake-secret".into(),
            session_token: None,
        };
        let err = S3Transport::new(config.clone()).probe().unwrap_err();
        assert!(err.to_string().contains("https"), "got: {err}");
        config.endpoint = String::new();
        config.secret_access_key = String::new();
        let err = S3Transport::new(config).probe().unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("SCHOLARA_S3_ENDPOINT"), "got: {msg}");
        assert!(msg.contains("SECRET"), "got: {msg}");
    }
}
