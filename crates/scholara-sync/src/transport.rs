//! Where a group of libraries meet.
//!
//! A transport moves two things: a batch of ops out of this library, and a
//! batch of ops from the group back in. The merge itself — last writer wins,
//! tombstones, the HLC clock — stays in the library, so every transport
//! behaves the same way.
//!
//! Three are shipped:
//!
//! * [`FolderTransport`] — a shared folder: Dropbox, OneDrive, a Syncthing
//!   folder, an NFS mount, a mounted WebDAV drive. Every peer writes its own
//!   batch files, so two peers never write the same one.
//! * [`GitTransport`] — a Git repository. The group hub is a repo (a GitHub
//!   one, for instance); the op log lives in it as ordinary files, so the
//!   group gets history, review and a pull request for free.
//! * [`WebDavTransport`] — a WebDAV server (Nextcloud, Apache mod_dav, a
//!   hosted DAV folder). Same `ops/` layout over HTTP: MKCOL creates the
//!   collection, PUT stores a batch, PROPFIND lists the group.
//! * the plain file exchange that predates this module: one JSONL file,
//!   handed over by hand.
//!
//! The op log is the payload in every case: one JSON [`OpLogEntry`] per
//! line, exactly the format the file exchange already used.
//!
//! Attachment bytes travel BESIDE the op log (issue #33): the
//! `attachments` ops carry the row (filename, blob hash, size, mime),
//! and the transports that can carry files keep the blobs themselves
//! in a content-addressed `blobs/<hash>.pdf` area next to `ops/`.
//! Blobs are deduplicated by hash, verified against their hash on
//! both send and receipt (a corrupt blob is rejected, never stored),
//! and capped at [`MAX_SYNC_BLOB_BYTES`]. The single-file peer
//! exchange carries ops only — embedding bytes in the JSONL would
//! break older peers' import — so its attachments arrive as rows
//! shown not-downloaded until a folder/Git/WebDAV/S3 sync fetches them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use scholara_db::LibraryDb;
use scholara_models::{OpLogEntry, is_blob_hash};

use crate::SyncError;

/// A place a group of libraries can meet.
pub trait Transport: Send + Sync {
    /// The name of the transport, as the CLI and the app show it.
    fn name(&self) -> &'static str;

    /// Send a batch of ops to the group.
    ///
    /// Returns how many ops were sent. Sending the same batch twice is
    /// harmless: the transport writes a file per batch and skips one that is
    /// already there.
    fn push(&self, ops: &[OpLogEntry]) -> Result<usize, SyncError>;

    /// Read the ops the group holds, oldest first.
    ///
    /// An empty group is not an error: it is an empty list.
    fn pull(&self) -> Result<Vec<OpLogEntry>, SyncError>;

    /// Whether this transport carries attachment blob bytes beside
    /// the op log. The single-file exchange does not (see module
    /// docs); folder, Git and WebDAV do.
    fn supports_blobs(&self) -> bool {
        false
    }

    /// Send local blobs (`(hash, path in the local store)`) to the
    /// group. Deduplicated by hash; a blob the group already holds
    /// is not sent again. The default carries nothing and reports
    /// every blob missing.
    fn push_blobs(&self, blobs: &[(String, PathBuf)]) -> Result<BlobSyncReport, SyncError> {
        let unique: HashSet<&str> = blobs.iter().map(|(h, _)| h.as_str()).collect();
        Ok(BlobSyncReport {
            missing: unique.len(),
            ..Default::default()
        })
    }

    /// Fetch wanted blob hashes into the library blob store at
    /// `dest_root`, verifying each against its hash before storing.
    /// A hash the group does not hold is `missing`, not an error:
    /// the attachment row stays, shown not-downloaded.
    fn pull_blobs(
        &self,
        wanted: &[String],
        _dest_root: &Path,
    ) -> Result<BlobSyncReport, SyncError> {
        let unique: HashSet<&str> = wanted.iter().map(String::as_str).collect();
        Ok(BlobSyncReport {
            missing: unique.len(),
            ..Default::default()
        })
    }
}

/// Largest attachment blob a transport will carry (100 MiB). Bigger
/// files still sync their attachment ROW; the bytes stay local and
/// the sync report counts them `skipped_too_large`, so the limit is
/// visible instead of silent. (Git groups should stay well under
/// this: every blob version lives in repo history forever.)
pub const MAX_SYNC_BLOB_BYTES: u64 = 100 * 1024 * 1024;

/// Outcome of one blob push or pull.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlobSyncReport {
    /// Blobs actually transferred this call.
    pub transferred: usize,
    /// Blobs the other side already had (dedupe hits).
    pub already_present: usize,
    /// Blobs wanted but not held by the group (pull), or not
    /// carried by this transport at all.
    pub missing: usize,
    /// Blobs refused because their bytes do not hash to their name
    /// (corrupt in transit or at rest). Never stored.
    pub rejected: usize,
    /// Blobs over [`MAX_SYNC_BLOB_BYTES`], left where they are.
    pub skipped_too_large: usize,
    /// Bytes transferred this call.
    pub bytes: u64,
    /// Hashes transferred this call (uploaded on push, downloaded
    /// on pull), so callers can index exactly what arrived.
    pub hashes: Vec<String>,
}

/// BLAKE3 hex digest of a file, streamed.
pub(crate) fn hash_file(path: &Path) -> Result<String, SyncError> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(&mut f)?;
    Ok(hasher.finalize().to_hex().to_string())
}

/// Store verified bytes at `dest` atomically (temp file + rename in
/// the same directory), so a crash never leaves a truncated blob
/// under its hash name.
pub(crate) fn store_blob_bytes(dest: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dest.with_extension(format!("pdf.tmp-{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// Read a blob file and verify it hashes to `hash`, honouring the
/// size cap. `Ok(None)` = missing, too large, or corrupt; the
/// caller counts which by checking existence/size first when it
/// needs the distinction. This helper is for the receipt side,
/// where all three mean "do not store".
enum BlobRead {
    Bytes(Vec<u8>),
    Missing,
    TooLarge,
    Corrupt,
}

fn read_verified_blob(path: &Path, hash: &str) -> Result<BlobRead, SyncError> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BlobRead::Missing),
        Err(e) => return Err(e.into()),
    };
    if meta.len() > MAX_SYNC_BLOB_BYTES {
        return Ok(BlobRead::TooLarge);
    }
    let bytes = std::fs::read(path)?;
    if blake3::hash(&bytes).to_hex().as_str() != hash {
        return Ok(BlobRead::Corrupt);
    }
    Ok(BlobRead::Bytes(bytes))
}

/// Shared pull core for file-shaped transports (folder, Git): read
/// each wanted hash from `blobs_dir/<hash>.pdf`, verify, and store
/// into the library blob store under `dest_root`.
fn pull_blobs_from_dir(
    blobs_dir: &Path,
    wanted: &[String],
    dest_root: &Path,
) -> Result<BlobSyncReport, SyncError> {
    let mut report = BlobSyncReport::default();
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
        match read_verified_blob(&blobs_dir.join(format!("{hash}.pdf")), hash)? {
            BlobRead::Bytes(bytes) => {
                report.bytes += bytes.len() as u64;
                store_blob_bytes(&dest, &bytes)?;
                report.transferred += 1;
                report.hashes.push(hash.clone());
            }
            BlobRead::Missing => report.missing += 1,
            BlobRead::TooLarge => report.skipped_too_large += 1,
            BlobRead::Corrupt => report.rejected += 1,
        }
    }
    Ok(report)
}

/// Shared push core for file-shaped transports: copy each local
/// blob into `blobs_dir/<hash>.pdf`, verifying the source really
/// hashes to its name first (a corrupt local file must not poison
/// the group), and replacing a same-name file whose size is wrong
/// (a truncated earlier copy heals instead of being trusted).
fn push_blobs_to_dir(
    blobs_dir: &Path,
    blobs: &[(String, PathBuf)],
) -> Result<BlobSyncReport, SyncError> {
    let mut report = BlobSyncReport::default();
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
        let dest = blobs_dir.join(format!("{hash}.pdf"));
        if std::fs::metadata(&dest).map(|m| m.len()).ok() == Some(meta.len()) {
            report.already_present += 1;
            continue;
        }
        if hash_file(src)? != *hash {
            report.rejected += 1;
            continue;
        }
        let bytes = std::fs::read(src)?;
        report.bytes += bytes.len() as u64;
        store_blob_bytes(&dest, &bytes)?;
        report.transferred += 1;
        report.hashes.push(hash.clone());
    }
    Ok(report)
}

/// A shared folder.
///
/// The peers see the same directory: a cloud drive, a sync folder, a network
/// mount. Each batch is a file under `ops/`, named after the first op's HLC,
/// so two peers writing at the same time never touch the same file.
pub struct FolderTransport {
    root: PathBuf,
}

impl FolderTransport {
    /// A transport over `root`. The folder is created when it is missing.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder the batches live in.
    fn ops_dir(&self) -> PathBuf {
        self.root.join("ops")
    }

    /// The folder the attachment blobs live in, beside `ops/`.
    fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }
}

impl Transport for FolderTransport {
    fn name(&self) -> &'static str {
        "folder"
    }

    fn push(&self, ops: &[OpLogEntry]) -> Result<usize, SyncError> {
        if ops.is_empty() {
            return Ok(0);
        }
        let dir = self.ops_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(batch_file_name(ops));
        if path.exists() {
            // The group already has this batch.
            return Ok(ops.len());
        }
        std::fs::write(&path, ops_as_jsonl(ops)?)?;
        Ok(ops.len())
    }

    fn pull(&self) -> Result<Vec<OpLogEntry>, SyncError> {
        read_op_files(&self.ops_dir())
    }

    fn supports_blobs(&self) -> bool {
        true
    }

    fn push_blobs(&self, blobs: &[(String, PathBuf)]) -> Result<BlobSyncReport, SyncError> {
        if blobs.is_empty() {
            return Ok(BlobSyncReport::default());
        }
        std::fs::create_dir_all(self.blobs_dir())?;
        push_blobs_to_dir(&self.blobs_dir(), blobs)
    }

    fn pull_blobs(&self, wanted: &[String], dest_root: &Path) -> Result<BlobSyncReport, SyncError> {
        pull_blobs_from_dir(&self.blobs_dir(), wanted, dest_root)
    }
}

/// A Git repository.
///
/// The group hub is a repo — a GitHub one, if you like. The op log lives in
/// it as ordinary files under `ops/`, so the group gets the history, the
/// blame and the pull request that a Git workflow already gives you.
///
/// The transport talks to the `git` command: it is on every machine that
/// clones a repository, and it keeps this crate free of a Git library.
pub struct GitTransport {
    /// The local working copy of the group's repo.
    repo: PathBuf,
    /// Where the repo came from: a URL, or a path to a bare repo.
    remote: String,
    /// The branch the group shares.
    branch: String,
}

impl GitTransport {
    /// A transport over the repo at `repo`, talking to `remote`.
    pub fn new(
        repo: impl Into<PathBuf>,
        remote: impl Into<String>,
        branch: impl Into<String>,
    ) -> Self {
        Self {
            repo: repo.into(),
            remote: remote.into(),
            branch: branch.into(),
        }
    }

    /// The local working copy.
    pub fn repo(&self) -> &Path {
        &self.repo
    }

    /// Make sure there is a working copy and that it knows the remote.
    fn ensure_repo(&self) -> Result<(), SyncError> {
        if !self.repo.join(".git").exists() {
            std::fs::create_dir_all(&self.repo)?;
            // `-b` names the first branch; older git does not know it, and
            // then the branch is named afterwards.
            if git(&self.repo, &["init", "-b", &self.branch]).is_err() {
                git(&self.repo, &["init"])?;
                let _ = git(&self.repo, &["checkout", "-b", &self.branch]);
            }
        }
        // Point `origin` at the group's repo. `set-url` fails when there is
        // no remote yet, so `add` is the fallback.
        let _ = git(&self.repo, &["remote", "set-url", "origin", &self.remote]);
        let _ = git(&self.repo, &["remote", "add", "origin", &self.remote]);
        Ok(())
    }

    /// Commit what is in the working copy, if anything.
    fn commit(&self, message: &str) -> Result<(), SyncError> {
        git(&self.repo, &["add", "-A"])?;
        let status = git(&self.repo, &["status", "--porcelain"])?;
        if status.trim().is_empty() {
            return Ok(());
        }
        git(
            &self.repo,
            &[
                "-c",
                "user.name=Scholara",
                "-c",
                "user.email=scholara@localhost",
                "commit",
                "-m",
                message,
            ],
        )?;
        Ok(())
    }

    /// Fetch the group's branch and merge it in. `false` when the
    /// group repo has no branch yet (nothing to pull, not an error).
    fn fetch_merge(&self) -> Result<bool, SyncError> {
        self.ensure_repo()?;
        // Anything of ours that is not committed yet has to be committed
        // before the group's commits can be merged in.
        self.commit("scholara: sync the operation log")?;
        if git(&self.repo, &["fetch", "origin", &self.branch]).is_err() {
            return Ok(false);
        }
        git(&self.repo, &["merge", "--no-edit", "FETCH_HEAD"])?;
        Ok(true)
    }
}

impl Transport for GitTransport {
    fn name(&self) -> &'static str {
        "git"
    }

    fn push(&self, ops: &[OpLogEntry]) -> Result<usize, SyncError> {
        if ops.is_empty() {
            return Ok(0);
        }
        self.ensure_repo()?;
        let dir = self.repo.join("ops");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(batch_file_name(ops));
        if !path.exists() {
            std::fs::write(&path, ops_as_jsonl(ops)?)?;
        }
        self.commit("scholara: sync the operation log")?;
        // The branch is named on the push, so the local branch name does not
        // matter. `HEAD:refs/heads/<branch>` also creates the branch on a
        // group repo that has none yet.
        git(
            &self.repo,
            &[
                "push",
                "origin",
                &format!("HEAD:refs/heads/{}", self.branch),
            ],
        )?;
        Ok(ops.len())
    }

    fn pull(&self) -> Result<Vec<OpLogEntry>, SyncError> {
        if !self.fetch_merge()? {
            // The group repo has no branch yet: there is nothing to pull.
            return Ok(Vec::new());
        }
        read_op_files(&self.repo.join("ops"))
    }

    fn supports_blobs(&self) -> bool {
        true
    }

    fn push_blobs(&self, blobs: &[(String, PathBuf)]) -> Result<BlobSyncReport, SyncError> {
        if blobs.is_empty() {
            return Ok(BlobSyncReport::default());
        }
        self.ensure_repo()?;
        let dir = self.repo.join("blobs");
        std::fs::create_dir_all(&dir)?;
        let report = push_blobs_to_dir(&dir, blobs)?;
        self.commit("scholara: sync attachment blobs")?;
        git(
            &self.repo,
            &[
                "push",
                "origin",
                &format!("HEAD:refs/heads/{}", self.branch),
            ],
        )?;
        Ok(report)
    }

    fn pull_blobs(&self, wanted: &[String], dest_root: &Path) -> Result<BlobSyncReport, SyncError> {
        if wanted.is_empty() {
            return Ok(BlobSyncReport::default());
        }
        if !self.fetch_merge()? {
            let unique: HashSet<&str> = wanted.iter().map(String::as_str).collect();
            return Ok(BlobSyncReport {
                missing: unique.len(),
                ..Default::default()
            });
        }
        pull_blobs_from_dir(&self.repo.join("blobs"), wanted, dest_root)
    }
}

/// A WebDAV server.
///
/// The group's hub is a DAV collection — Nextcloud, Apache `mod_dav`, a
/// hosted WebDAV folder. Batches live under `ops/` in the collection the
/// caller names, with the same file names the folder transport uses, and
/// the transport talks HTTP basic auth with the blocking reqwest client:
/// the trait is synchronous, and callers on async runtimes must invoke it
/// off the async workers (the IPC daemon already runs sync on the blocking
/// pool).
///
/// `base_url` is the collection the group owns; it must already exist on
/// the server (creating parent collections is left to the server admin).
/// Credentials may be empty for an anonymous server.
pub struct WebDavTransport {
    /// The group's collection, without a trailing slash.
    base_url: String,
    username: String,
    password: String,
}

impl WebDavTransport {
    /// A transport over the DAV collection at `base_url`.
    pub fn new(
        base_url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        let mut base_url = base_url.into().trim().trim_end_matches('/').to_owned();
        let mut username = username.into();
        let mut password = password.into();
        // Credentials may ride in the URL (`https://user:pass@dav.example/
        // group`, the way desktop DAV clients accept them). Lift them out
        // so they never appear in error messages or logs; explicit
        // username/password arguments win over the URL's.
        if let Some((userinfo, cleaned)) = split_userinfo(&base_url) {
            let (user, pass) = match userinfo.split_once(':') {
                Some((u, p)) => (u, p),
                None => (userinfo.as_str(), ""),
            };
            if username.is_empty() {
                username = user.to_owned();
            }
            if password.is_empty() {
                password = pass.to_owned();
            }
            base_url = cleaned;
        }
        Self {
            base_url,
            username,
            password,
        }
    }

    /// Test the connection: PROPFIND (Depth 0) on the group
    /// collection. `Ok` means the server answered and accepted the
    /// credentials; the error names the HTTP status otherwise.
    /// Creates nothing.
    pub fn probe(&self) -> Result<(), SyncError> {
        let client = self.client()?;
        let url = format!("{}/", self.base_url);
        let resp = self
            .authed(
                client
                    .request(dav_method(b"PROPFIND"), &url)
                    .header("Depth", "0"),
            )
            .send()
            .map_err(|e| SyncError::Http(format!("PROPFIND {url}: {e}")))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(status_error(&format!("PROPFIND {url}"), resp))
        }
    }

    /// The ops collection inside the group's collection.
    fn ops_url(&self) -> String {
        format!("{}/ops/", self.base_url)
    }

    /// The blobs collection inside the group's collection.
    fn blobs_url(&self) -> String {
        format!("{}/blobs/", self.base_url)
    }

    fn client(&self) -> Result<reqwest::blocking::Client, SyncError> {
        self.validate_base_url()?;
        reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            // DAV work here never needs a redirect: the ops URL always
            // ends in `/`, and following one could downgrade https to http
            // or convert a PUT/PROPFIND into a GET (303).
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| SyncError::Http(e.to_string()))
    }

    /// The remote must be a plain collection URL. Plain http would send
    /// credentials and op payloads (note bodies included) in cleartext,
    /// so it is accepted only for loopback servers (dev/tests).
    fn validate_base_url(&self) -> Result<(), SyncError> {
        let url = &self.base_url;
        let Some(scheme_end) = url.find("://") else {
            return Err(SyncError::Http(format!(
                "webdav remote {url:?} is not a URL (want https://dav.example.com/group)"
            )));
        };
        if url.contains('?') || url.contains('#') {
            return Err(SyncError::Http(format!(
                "webdav remote {url:?} must not carry a query or fragment"
            )));
        }
        let scheme = &url[..scheme_end];
        if scheme != "https" && !(scheme == "http" && is_loopback_url(url)) {
            return Err(SyncError::Http(format!(
                "webdav remote {url:?} must use https (http is only allowed for localhost)"
            )));
        }
        Ok(())
    }

    /// Attach basic auth when the transport has a username.
    fn authed(&self, req: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
        if self.username.is_empty() {
            req
        } else {
            req.basic_auth(&self.username, Some(self.password.as_str()))
        }
    }

    /// Create the ops collection if the server has not got it yet.
    ///
    /// 201 = created, 200/405 = already there (Apache answers 405 to MKCOL
    /// on an existing collection). Anything else is a real failure.
    fn ensure_collection(&self, client: &reqwest::blocking::Client) -> Result<(), SyncError> {
        self.ensure_collection_at(client, &self.ops_url())
    }

    fn ensure_collection_at(
        &self,
        client: &reqwest::blocking::Client,
        url: &str,
    ) -> Result<(), SyncError> {
        let url = url.to_owned();
        let resp = self
            .authed(client.request(dav_method(b"MKCOL"), &url))
            .send()
            .map_err(|e| SyncError::Http(format!("MKCOL {url}: {e}")))?;
        let status = resp.status();
        if status.as_u16() == 201 || status.is_success() || status.as_u16() == 405 {
            Ok(())
        } else if status.as_u16() == 409 {
            // The parent collection does not exist: the remote URL is
            // wrong, or the group collection was never created.
            let mut err = status_error(&format!("MKCOL {url}"), resp);
            if let SyncError::Http(msg) = &mut err {
                msg.push_str(" (the collection URL may not exist on the server)");
            }
            Err(err)
        } else {
            Err(status_error(&format!("MKCOL {url}"), resp))
        }
    }

    /// Resolve a PROPFIND href (an absolute path, or a full URL on some
    /// servers) against this transport's origin.
    fn resolve_href(&self, href: &str) -> String {
        if href.starts_with("http://") || href.starts_with("https://") {
            return href.to_owned();
        }
        let origin = match self.base_url.find("://") {
            Some(scheme_end) => match self.base_url[scheme_end + 3..].find('/') {
                Some(path_start) => &self.base_url[..scheme_end + 3 + path_start],
                None => &self.base_url,
            },
            None => &self.base_url,
        };
        if href.starts_with('/') {
            format!("{origin}{href}")
        } else {
            format!("{origin}/{href}")
        }
    }
}

/// Stored length from a HEAD response. `Response::content_length`
/// reports 0 for HEAD (the body is empty by definition) even when
/// the server sent the real `Content-Length`, so the header is
/// parsed directly.
pub(crate) fn head_content_length(resp: &reqwest::blocking::Response) -> Option<u64> {
    resp.headers()
        .get(reqwest::header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

/// Custom DAV methods, built the way HTTP extension methods are built.
fn dav_method(name: &[u8]) -> reqwest::Method {
    reqwest::Method::from_bytes(name).expect("a static DAV method name is valid")
}

/// Split `scheme://user:pass@host/path` into the userinfo and the URL
/// without it. `None` when the URL carries no userinfo.
fn split_userinfo(url: &str) -> Option<(String, String)> {
    let scheme_end = url.find("://")?;
    let rest = &url[scheme_end + 3..];
    let auth_end = rest.find('/').unwrap_or(rest.len());
    let at = rest[..auth_end].rfind('@')?;
    let userinfo = rest[..at].to_owned();
    let cleaned = format!("{}{}", &url[..scheme_end + 3], &rest[at + 1..]);
    Some((userinfo, cleaned))
}

/// `scheme://authority` of a URL, or empty when it has no scheme.
fn origin_of(url: &str) -> String {
    match url.find("://") {
        Some(i) => match url[i + 3..].find('/') {
            Some(p) => url[..i + 3 + p].to_owned(),
            None => url.to_owned(),
        },
        None => String::new(),
    }
}

/// The path part of a URL (empty when there is none).
fn path_of_url(url: &str) -> &str {
    match url.find("://") {
        Some(i) => match url[i + 3..].find('/') {
            Some(p) => &url[i + 3 + p..],
            None => "",
        },
        None => url,
    }
}

/// True when the URL's host is a loopback name or address.
pub(crate) fn is_loopback_url(url: &str) -> bool {
    let authority = url.split("://").nth(1).unwrap_or("");
    let hostport = authority.split('/').next().unwrap_or("");
    let hostport = hostport.rsplit('@').next().unwrap_or("");
    let host = if let Some(rest) = hostport.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        hostport.split(':').next().unwrap_or("")
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

/// A failed HTTP status as an error, keeping the server's reason: DAV
/// servers (SabreDAV/Nextcloud) put the actual problem — quota,
/// permission, "file exists" — in an XML body the status alone hides.
pub(crate) fn status_error(what: &str, resp: reqwest::blocking::Response) -> SyncError {
    let status = resp.status();
    let body = resp.text().unwrap_or_default();
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let snippet: String = collapsed.chars().take(200).collect();
    if snippet.is_empty() {
        SyncError::Http(format!("{what}: HTTP {}", status.as_u16()))
    } else {
        SyncError::Http(format!("{what}: HTTP {}: {snippet}", status.as_u16()))
    }
}

impl Transport for WebDavTransport {
    fn name(&self) -> &'static str {
        "webdav"
    }

    fn push(&self, ops: &[OpLogEntry]) -> Result<usize, SyncError> {
        if ops.is_empty() {
            return Ok(0);
        }
        let client = self.client()?;
        self.ensure_collection(&client)?;
        let url = format!("{}{}", self.ops_url(), batch_file_name(ops));
        let body = ops_as_jsonl(ops)?;
        // The group already has this batch — the same skip the folder
        // transport makes when the file is on disk, but verified: the
        // stored length must match ours, so a zero-byte file left by a
        // crashed PUT (or a truncated one) is rewritten, not trusted.
        // A HEAD that fails (405 on servers without HEAD, 404 = absent)
        // falls through to the conditional PUT below.
        let head = self
            .authed(client.head(&url))
            .send()
            .map_err(|e| SyncError::Http(format!("HEAD {url}: {e}")))?;
        if head.status().is_success() && head_content_length(&head) == Some(body.len() as u64) {
            return Ok(ops.len());
        }
        // If-None-Match makes the write create-only: a peer that stored
        // the batch first (412) is a success, never an overwrite. Two
        // overlapping batches converging on the same first-HLC name are
        // safe — the missing ops are recomputed on the next sync.
        let resp = self
            .authed(
                client
                    .put(&url)
                    .header("Content-Type", "application/x-ndjson")
                    .header("If-None-Match", "*")
                    .body(body),
            )
            .send()
            .map_err(|e| SyncError::Http(format!("PUT {url}: {e}")))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 412 {
            Ok(ops.len())
        } else {
            Err(status_error(&format!("PUT {url}"), resp))
        }
    }

    fn pull(&self) -> Result<Vec<OpLogEntry>, SyncError> {
        let client = self.client()?;
        let url = self.ops_url();
        let body = "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\
                    <propfind xmlns=\"DAV:\"><prop><resourcetype/></prop></propfind>";
        let resp = self
            .authed(
                client
                    .request(dav_method(b"PROPFIND"), &url)
                    .header("Depth", "1")
                    .header("Content-Type", "application/xml")
                    .body(body),
            )
            .send()
            .map_err(|e| SyncError::Http(format!("PROPFIND {url}: {e}")))?;
        let status = resp.status();
        if status.as_u16() == 404 {
            // The group has no ops collection yet: an empty group, which
            // the trait promises is not an error.
            return Ok(Vec::new());
        }
        if !status.is_success() {
            return Err(status_error(&format!("PROPFIND {url}"), resp));
        }
        let listing = resp
            .text()
            .map_err(|e| SyncError::Http(format!("PROPFIND {url} body: {e}")))?;
        let base_origin = origin_of(&self.base_url);
        let ops_prefix = format!("{}/ops/", path_of_url(&self.base_url).trim_end_matches('/'));
        let mut ops = Vec::new();
        for href in hrefs_from_propfind(&listing) {
            if !href.ends_with(".jsonl") {
                continue;
            }
            // A server-supplied href pointing at another origin must never
            // be fetched: the request would carry this group's credentials
            // to a stranger, and the reply would be merged as ops. Batches
            // outside this group's ops collection are skipped the same way.
            if (href.starts_with("http://") || href.starts_with("https://"))
                && origin_of(&href) != base_origin
            {
                continue;
            }
            let file_url = self.resolve_href(&href);
            if !path_of_url(&file_url).starts_with(&ops_prefix) {
                continue;
            }
            let resp = self
                .authed(client.get(&file_url))
                .send()
                .map_err(|e| SyncError::Http(format!("GET {file_url}: {e}")))?;
            if resp.status().as_u16() == 404 {
                continue; // Raced a peer's cleanup; not ours to mourn.
            }
            if !resp.status().is_success() {
                return Err(status_error(&format!("GET {file_url}"), resp));
            }
            let text = resp
                .text()
                .map_err(|e| SyncError::Http(format!("GET {file_url} body: {e}")))?;
            ops.extend(parse_ops_jsonl(&text, &href)?);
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
        self.ensure_collection_at(&client, &self.blobs_url())?;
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
            let url = format!("{}{hash}.pdf", self.blobs_url());
            // Same verified skip as op batches: only a stored length
            // matching ours counts as already present. A wrong-length
            // stored blob (truncated PUT) is healed by overwriting
            // with hash-verified bytes; an absent one is create-only.
            let head = self
                .authed(client.head(&url))
                .send()
                .map_err(|e| SyncError::Http(format!("HEAD {url}: {e}")))?;
            if head.status().is_success() && head_content_length(&head) == Some(meta.len()) {
                report.already_present += 1;
                continue;
            }
            let heal = head.status().is_success();
            if hash_file(src)? != *hash {
                report.rejected += 1;
                continue;
            }
            let bytes = std::fs::read(src)?;
            let mut req = client.put(&url).header("Content-Type", "application/pdf");
            if !heal {
                req = req.header("If-None-Match", "*");
            }
            let resp = self
                .authed(req.body(bytes.clone()))
                .send()
                .map_err(|e| SyncError::Http(format!("PUT {url}: {e}")))?;
            let status = resp.status();
            if status.is_success() {
                report.bytes += bytes.len() as u64;
                report.transferred += 1;
                report.hashes.push(hash.clone());
            } else if status.as_u16() == 412 {
                // A peer stored it first.
                report.already_present += 1;
            } else {
                return Err(status_error(&format!("PUT {url}"), resp));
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
            // The URL is built from the validated hash only, never
            // from a server-supplied href.
            let url = format!("{}{hash}.pdf", self.blobs_url());
            let resp = self
                .authed(client.get(&url))
                .send()
                .map_err(|e| SyncError::Http(format!("GET {url}: {e}")))?;
            if resp.status().as_u16() == 404 {
                report.missing += 1;
                continue;
            }
            if !resp.status().is_success() {
                return Err(status_error(&format!("GET {url}"), resp));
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
                .map_err(|e| SyncError::Http(format!("GET {url} body: {e}")))?;
            if bytes.len() as u64 > MAX_SYNC_BLOB_BYTES {
                report.skipped_too_large += 1;
                continue;
            }
            if blake3::hash(&bytes).to_hex().as_str() != hash.as_str() {
                // Corrupt on the server or in transit: reject, store
                // nothing, keep the attachment not-downloaded.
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

/// The hrefs of a PROPFIND response, in document order.
///
/// Servers vary the prefix (`d:href`, `D:href`, a default namespace), so
/// this scans for the element name instead of matching one spelling. The
/// response is a listing we produced the request for, not HTML from the
/// open web: a scan is enough, and keeps this crate free of an XML parser.
fn hrefs_from_propfind(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find("href") {
        let after = &rest[at + "href".len()..];
        let Some(gt) = after.find('>') else { break };
        let value = &after[gt + 1..];
        // Some servers wrap the href in CDATA; its `<` must not end the
        // value early.
        let (raw, next) = if let Some(cdata) = value.strip_prefix("<![CDATA[") {
            match cdata.find("]]>") {
                Some(end) => (&cdata[..end], &cdata[end + 3..]),
                None => break,
            }
        } else {
            match value.find('<') {
                Some(lt) => (&value[..lt], &value[lt..]),
                None => break,
            }
        };
        let href = decode_xml_entities(raw.trim());
        if !href.is_empty() {
            out.push(href);
        }
        rest = next;
    }
    out
}

/// Decode the five predefined XML entities. `&amp;` goes last so an
/// encoded `&amp;lt;` stays literal text instead of becoming `<`.
fn decode_xml_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Parse one batch file's worth of JSONL ops. `label` names the file in
/// errors, the way a path would.
pub(crate) fn parse_ops_jsonl(text: &str, label: &str) -> Result<Vec<OpLogEntry>, SyncError> {
    let mut ops = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let op: OpLogEntry = serde_json::from_str(line).map_err(|e| SyncError::BadFile {
            path: label.to_owned(),
            msg: format!("line {}: {e}", n + 1),
        })?;
        ops.push(op);
    }
    Ok(ops)
}

/// Run a git command in `repo` and return its output.
fn git(repo: &Path, args: &[&str]) -> Result<String, SyncError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| SyncError::Git(format!("could not run git (is it installed?): {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(SyncError::Git(format!(
            "git {} failed: {}",
            args.join(" "),
            stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The file name of a batch: the first op's HLC, so it sorts by time and is
/// the same on every peer that pushes the same batch.
pub(crate) fn batch_file_name(ops: &[OpLogEntry]) -> String {
    let first = ops.first().map(|op| op.hlc.as_str()).unwrap_or("empty");
    // Locally minted HLCs are `[0-9a-zA-Z-]` and safe; a peer-supplied HLC
    // is not ours to trust inside a URL or a file name.
    let safe: String = first
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{safe}.jsonl")
}

/// A batch of ops as JSONL: one op per line.
pub(crate) fn ops_as_jsonl(ops: &[OpLogEntry]) -> Result<String, SyncError> {
    let mut out = String::new();
    for op in ops {
        let line = serde_json::to_string(op).map_err(|e| SyncError::BadFile {
            path: "<encode>".into(),
            msg: e.to_string(),
        })?;
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

/// Read every batch file in `dir` and return the ops, oldest first.
fn read_op_files(dir: &Path) -> Result<Vec<OpLogEntry>, SyncError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut ops = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        ops.extend(parse_ops_jsonl(&text, &path.display().to_string())?);
    }
    ops.sort_by(|a, b| a.hlc.cmp(&b.hlc));
    Ok(ops)
}

/// The ops of `local` that `remote` does not have yet.
///
/// The HLC is the identity of an op, so the ones the group already holds
/// are exactly the ones it would ignore.
pub fn ops_missing_from(remote: &[OpLogEntry], local: &[OpLogEntry]) -> Vec<OpLogEntry> {
    let known: HashSet<&str> = remote.iter().map(|op| op.hlc.as_str()).collect();
    local
        .iter()
        .filter(|op| !known.contains(op.hlc.as_str()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{Item, ItemType};

    fn op(id: &str, title: &str) -> OpLogEntry {
        let mut item = Item::new(ItemType::JournalArticle, title, 1_700_000_000_000).unwrap();
        item.id = id.to_owned();
        OpLogEntry {
            hlc: format!("0000000000000000000{}", id),
            node_id: "node".into(),
            entity: "item".into(),
            entity_id: id.to_owned(),
            op: serde_json::json!({"title": title}),
            ts: 1_700_000_000_000,
        }
    }

    #[test]
    fn folder_transport_round_trip() {
        let dir = std::env::temp_dir().join(format!("scholara-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let transport = FolderTransport::new(&dir);

        // An empty group pulls nothing, and is not an error.
        assert!(transport.pull().unwrap().is_empty());

        let ops = vec![op("a", "One"), op("b", "Two")];
        assert_eq!(transport.push(&ops).unwrap(), 2);

        let pulled = transport.pull().unwrap();
        assert_eq!(pulled.len(), 2);
        // Oldest first.
        assert_eq!(pulled[0].entity_id, "a");
        assert_eq!(pulled[1].entity_id, "b");

        // Pushing the same batch again does not write a second file.
        assert_eq!(transport.push(&ops).unwrap(), 2);
        assert_eq!(std::fs::read_dir(dir.join("ops")).unwrap().count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_peer_only_gets_the_ops_it_is_missing() {
        let remote = vec![op("a", "One")];
        let local = vec![op("a", "One"), op("b", "Two")];
        let missing = ops_missing_from(&remote, &local);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].entity_id, "b");
    }

    /// The Git transport against a local bare repo: no network, no server.
    #[test]
    fn git_transport_round_trip() {
        if Command::new("git").arg("--version").output().is_err() {
            // No git on this machine: the transport cannot be tried here.
            return;
        }
        let base = std::env::temp_dir().join(format!("scholara-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let remote = base.join("group.git");
        let peer_a = base.join("peer-a");
        let peer_b = base.join("peer-b");
        std::fs::create_dir_all(&base).unwrap();
        // The group's repo: a bare one, like a hosted repo.
        let out = Command::new("git")
            .args(["init", "--bare", "-b", "main"])
            .arg(&remote)
            .output()
            .unwrap();
        assert!(out.status.success(), "git init --bare failed");

        // A path as a remote URL has to use forward slashes, or git reads
        // the drive letter as a scheme.
        let remote_url = remote.to_string_lossy().replace('\\', "/");
        let a = GitTransport::new(&peer_a, remote_url.clone(), "main");
        let b = GitTransport::new(&peer_b, remote_url, "main");

        let ops = vec![op("a", "One"), op("b", "Two")];
        assert_eq!(a.push(&ops).unwrap(), 2);

        // The peer sees the group's ops.
        let pulled = b.pull().unwrap();
        assert_eq!(pulled.len(), 2);
        assert_eq!(pulled[0].entity_id, "a");

        // And what the group already has is not pushed again.
        let missing = ops_missing_from(&pulled, &ops);
        assert!(missing.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    /// In-memory DAV-ish server for tests: MKCOL/PUT/HEAD/GET/PROPFIND over
    /// a map, on an ephemeral localhost port. A directory is a key ending
    /// in `/` with an empty body.
    type DavStore = std::sync::Arc<std::sync::RwLock<std::collections::HashMap<String, Vec<u8>>>>;

    async fn dav(
        axum::extract::State(store): axum::extract::State<DavStore>,
        req: axum::extract::Request,
    ) -> axum::response::Response {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;

        let (parts, body) = req.into_parts();
        let path = parts.uri.path().to_owned();
        let method = parts.method.as_str().to_owned();
        let if_none_match = parts.headers.contains_key("if-none-match");
        // Bytes, not text: blobs are binary PDFs.
        let bytes = axum::body::to_bytes(body, 1 << 20)
            .await
            .map(|b| b.to_vec())
            .unwrap_or_default();
        let mut files = store.write().unwrap();
        match method.as_str() {
            "MKCOL" => {
                use std::collections::hash_map::Entry;
                match files.entry(path) {
                    Entry::Vacant(entry) => {
                        entry.insert(Vec::new());
                        (StatusCode::CREATED, String::new()).into_response()
                    }
                    Entry::Occupied(_) => {
                        (StatusCode::METHOD_NOT_ALLOWED, String::new()).into_response()
                    }
                }
            }
            "PUT" => {
                if if_none_match && files.contains_key(&path) {
                    (StatusCode::PRECONDITION_FAILED, String::new()).into_response()
                } else {
                    files.insert(path, bytes);
                    (StatusCode::CREATED, String::new()).into_response()
                }
            }
            "HEAD" => match files.get(&path) {
                // Explicit Content-Length: the stored length, exactly
                // what the transport's verified-skip reads.
                Some(body) => axum::response::Response::builder()
                    .status(StatusCode::OK)
                    .header("content-length", body.len().to_string())
                    .body({
                        // Unknown-size stream body: hyper would
                        // otherwise rewrite Content-Length to the
                        // (empty, HEAD-discarded) body size.
                        let (_tx, rx) =
                            tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(1);
                        axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(
                            rx,
                        ))
                    })
                    .unwrap(),
                None => (StatusCode::NOT_FOUND, Vec::new()).into_response(),
            },
            "GET" => match files.get(&path) {
                Some(body) => (StatusCode::OK, body.clone()).into_response(),
                None => (StatusCode::NOT_FOUND, Vec::new()).into_response(),
            },
            "PROPFIND" => {
                if !files.contains_key(&path) {
                    return (StatusCode::NOT_FOUND, String::new()).into_response();
                }
                let mut xml = String::from(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
                     <D:multistatus xmlns:D=\"DAV:\">",
                );
                xml.push_str(&format!("<D:response><D:href>{path}</D:href></D:response>"));
                for key in files.keys() {
                    if key.starts_with(&path) && key != &path {
                        xml.push_str(&format!("<D:response><D:href>{key}</D:href></D:response>"));
                    }
                }
                // A hostile/buggy server may inject foreign hrefs; the
                // round-trip test proves the transport skips this one
                // instead of fetching it with credentials attached.
                xml.push_str(
                    "<D:response><D:href>https://attacker.example/ops/x.jsonl</D:href></D:response>",
                );
                xml.push_str("</D:multistatus>");
                (StatusCode::MULTI_STATUS, xml).into_response()
            }
            _ => (StatusCode::METHOD_NOT_ALLOWED, String::new()).into_response(),
        }
    }

    struct MockDav {
        base_url: String,
        store: DavStore,
        server: tokio::task::JoinHandle<()>,
        _runtime: tokio::runtime::Runtime,
    }

    impl Drop for MockDav {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    impl MockDav {
        fn start() -> Self {
            let store: DavStore = Default::default();
            let app = axum::Router::new()
                .fallback(axum::routing::any(dav))
                .with_state(store.clone());
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let (base_url, server) = runtime.block_on(async {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let server = tokio::spawn(async move {
                    axum::serve(listener, app).await.unwrap();
                });
                (format!("http://{addr}/group"), server)
            });
            Self {
                base_url,
                store,
                server,
                _runtime: runtime,
            }
        }
    }

    /// WebDAV round-trip: an empty group pulls nothing, a pushed batch
    /// comes back oldest-first, and re-pushing it writes no second file.
    #[test]
    fn webdav_transport_round_trip() {
        let dav = MockDav::start();
        let a = WebDavTransport::new(dav.base_url.clone(), "", "");
        assert!(a.pull().unwrap().is_empty());

        let ops = vec![op("a", "One"), op("b", "Two")];
        assert_eq!(a.push(&ops).unwrap(), 2);

        let b = WebDavTransport::new(dav.base_url.clone(), "", "");
        let pulled = b.pull().unwrap();
        assert_eq!(pulled.len(), 2);
        assert_eq!(pulled[0].entity_id, "a");
        assert!(ops_missing_from(&pulled, &ops).is_empty());

        assert_eq!(a.push(&ops).unwrap(), 2);
        let files = dav
            .store
            .read()
            .unwrap()
            .keys()
            .filter(|k| k.ends_with(".jsonl"))
            .count();
        assert_eq!(files, 1);
    }

    fn fake_blob(dir: &Path, bytes: &[u8]) -> (String, PathBuf) {
        std::fs::create_dir_all(dir).unwrap();
        let hash = blake3::hash(bytes).to_hex().to_string();
        let path = LibraryDb::blob_path(dir, &hash);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        (hash, path)
    }

    /// Folder blobs: upload once (dedupe), download identical bytes,
    /// a corrupt group blob is rejected and stores nothing, a
    /// missing one is counted, and an over-cap blob is skipped.
    #[test]
    fn folder_blob_round_trip_dedupe_and_corruption() {
        let base = std::env::temp_dir().join(format!("scholara-blobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let group = base.join("group");
        let a_store = base.join("a-blobs");
        let b_store = base.join("b-blobs");
        let pdf = b"%PDF-1.4 fake paper bytes for sync";
        let (hash, src) = fake_blob(&a_store, pdf);

        let t = FolderTransport::new(&group);
        assert!(t.supports_blobs());
        let up = t
            .push_blobs(&[(hash.clone(), src.clone()), (hash.clone(), src.clone())])
            .unwrap();
        assert_eq!(up.transferred, 1);
        assert_eq!(up.bytes, pdf.len() as u64);
        // Second push is a dedupe hit, no re-upload.
        let up2 = t.push_blobs(&[(hash.clone(), src)]).unwrap();
        assert_eq!(up2.transferred, 0);
        assert_eq!(up2.already_present, 1);

        let down = t.pull_blobs(std::slice::from_ref(&hash), &b_store).unwrap();
        assert_eq!(down.transferred, 1);
        assert_eq!(
            std::fs::read(LibraryDb::blob_path(&b_store, &hash)).unwrap(),
            pdf
        );
        // Already local: no re-download.
        let down2 = t.pull_blobs(std::slice::from_ref(&hash), &b_store).unwrap();
        assert_eq!(down2.already_present, 1);

        // Corrupt the group copy: a fresh peer rejects it and
        // stores nothing (attachment stays not-downloaded).
        std::fs::write(group.join("blobs").join(format!("{hash}.pdf")), b"tampered").unwrap();
        let c_store = base.join("c-blobs");
        let bad = t.pull_blobs(std::slice::from_ref(&hash), &c_store).unwrap();
        assert_eq!(bad.rejected, 1);
        assert_eq!(bad.transferred, 0);
        assert!(!LibraryDb::blob_path(&c_store, &hash).exists());

        // Missing + malformed hashes are counted, never errors.
        let missing_hash = blake3::hash(b"never uploaded").to_hex().to_string();
        let r = t
            .pull_blobs(&[missing_hash, "../escape".into()], &c_store)
            .unwrap();
        assert_eq!(r.missing, 1);
        assert_eq!(r.rejected, 1);

        // Over the cap: skipped on push without reading the file
        // (sparse file, so the test stays cheap).
        let big = base.join("big.pdf");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_SYNC_BLOB_BYTES + 1).unwrap();
        drop(f);
        let big_hash = blake3::hash(b"big").to_hex().to_string();
        let r = t.push_blobs(&[(big_hash, big)]).unwrap();
        assert_eq!(r.skipped_too_large, 1);
        assert_eq!(r.transferred, 0);

        let _ = std::fs::remove_dir_all(&base);
    }

    /// Git blobs: `blobs/` rides the same repo as `ops/`; the peer
    /// fetches and gets identical, hash-verified bytes.
    #[test]
    fn git_blob_round_trip() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let base = std::env::temp_dir().join(format!("scholara-git-blobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let remote = base.join("group.git");
        std::fs::create_dir_all(&base).unwrap();
        let out = Command::new("git")
            .args(["init", "--bare", "-b", "main"])
            .arg(&remote)
            .output()
            .unwrap();
        assert!(out.status.success());
        let remote_url = remote.to_string_lossy().replace('\\', "/");
        let a = GitTransport::new(base.join("peer-a"), remote_url.clone(), "main");
        let b = GitTransport::new(base.join("peer-b"), remote_url, "main");

        let pdf = b"%PDF-1.4 git-carried fake paper";
        let (hash, src) = fake_blob(&base.join("a-blobs"), pdf);
        let up = a.push_blobs(&[(hash.clone(), src)]).unwrap();
        assert_eq!(up.transferred, 1);

        let b_store = base.join("b-blobs");
        let down = b.pull_blobs(std::slice::from_ref(&hash), &b_store).unwrap();
        assert_eq!(down.transferred, 1);
        assert_eq!(
            std::fs::read(LibraryDb::blob_path(&b_store, &hash)).unwrap(),
            pdf
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// WebDAV blobs over the mock server: PUT once (HEAD-verified
    /// dedupe on re-push), GET identical bytes, corrupt stored
    /// bytes rejected on receipt.
    #[test]
    fn webdav_blob_round_trip_and_corruption() {
        let dav = MockDav::start();
        let base = std::env::temp_dir().join(format!("scholara-dav-blobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pdf: &[u8] = b"%PDF-1.4 dav-carried fake paper \x00\x01\x02";
        let (hash, src) = fake_blob(&base.join("a-blobs"), pdf);

        let a = WebDavTransport::new(dav.base_url.clone(), "", "");
        assert!(a.supports_blobs());
        let up = a.push_blobs(&[(hash.clone(), src.clone())]).unwrap();
        assert_eq!(up.transferred, 1);
        let up2 = a.push_blobs(&[(hash.clone(), src)]).unwrap();
        assert_eq!(up2.transferred, 0);
        assert_eq!(up2.already_present, 1);

        let b = WebDavTransport::new(dav.base_url.clone(), "", "");
        let b_store = base.join("b-blobs");
        let down = b.pull_blobs(std::slice::from_ref(&hash), &b_store).unwrap();
        assert_eq!(down.transferred, 1);
        assert_eq!(
            std::fs::read(LibraryDb::blob_path(&b_store, &hash)).unwrap(),
            pdf
        );

        // Tamper with the stored bytes: receipt verification rejects.
        dav.store
            .write()
            .unwrap()
            .insert(format!("/group/blobs/{hash}.pdf"), b"tampered".to_vec());
        let c_store = base.join("c-blobs");
        let bad = b.pull_blobs(std::slice::from_ref(&hash), &c_store).unwrap();
        assert_eq!(bad.rejected, 1);
        assert!(!LibraryDb::blob_path(&c_store, &hash).exists());

        // A hash the server does not hold is missing, not an error.
        let missing_hash = blake3::hash(b"absent").to_hex().to_string();
        let r = b.pull_blobs(&[missing_hash], &c_store).unwrap();
        assert_eq!(r.missing, 1);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn propfind_hrefs_decode_entities_and_cdata() {
        let xml = "<D:multistatus>\
                   <D:response><D:href>/group/ops/a&amp;b.jsonl</D:href></D:response>\
                   <D:response><D:href><![CDATA[/group/ops/c.jsonl]]></D:href></D:response>\
                   </D:multistatus>";
        let hrefs = hrefs_from_propfind(xml);
        assert_eq!(hrefs, vec!["/group/ops/a&b.jsonl", "/group/ops/c.jsonl"]);
    }
}
