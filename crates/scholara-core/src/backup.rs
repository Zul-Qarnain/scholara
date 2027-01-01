//! Whole-library backup and restore: one `.zip` file.
//!
//! The format is documented in `docs/BACKUP.md`. In short:
//!
//! ```text
//! manifest.json        {"format":"scholara-backup","version":1,
//!                       "created_at":"2027-01-01T00:00:00Z",
//!                       "app_version":"0.1.0-alpha.9"}
//! library.sqlite       consistent snapshot (VACUUM INTO)
//! settings.json        device preferences, when the file exists
//! attachments/<blake3>.pdf   every referenced attachment blob present
//! ```
//!
//! Creating a backup is a read: the snapshot is taken with
//! `VACUUM INTO`, so it is consistent even while the daemon writes.
//! Restoring replaces files, so it is split in two: [`stage_restore`]
//! extracts and fully validates an archive into a staging directory
//! (manifest, SQLite integrity, attachment hashes) without touching the
//! library, and [`install_staged_restore`] then makes timestamped
//! safety copies of the current database and settings beside the
//! originals before installing anything. Callers must guarantee no
//! writer connection is open on the library while installing — the
//! daemon route (`AppEngine::restore_backup`, over IPC) swaps its own
//! connection under its lock, and the direct CLI route refuses to run
//! while a daemon is listening.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use scholara_db::{DbError, LibraryDb};
use scholara_models::is_blob_hash;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The `format` value every backup manifest carries.
pub const BACKUP_FORMAT: &str = "scholara-backup";
/// The backup format version this build writes and reads.
pub const BACKUP_VERSION: u32 = 1;

/// Why a backup or restore was refused.
#[derive(Debug, Error)]
pub enum BackupError {
    /// Filesystem failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Database failure.
    #[error("db: {0}")]
    Db(#[from] DbError),
    /// The archive could not be read or written as a zip.
    #[error("archive: {0}")]
    Archive(String),
    /// The archive is not a valid Scholara backup.
    #[error("invalid backup: {0}")]
    Invalid(String),
}

impl From<zip::result::ZipError> for BackupError {
    fn from(error: zip::result::ZipError) -> Self {
        BackupError::Archive(error.to_string())
    }
}

/// `manifest.json`: what this archive is, and when it was made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupManifest {
    /// Always [`BACKUP_FORMAT`].
    pub format: String,
    /// Format version; this build writes and reads [`BACKUP_VERSION`].
    pub version: u32,
    /// Creation time, ISO 8601 UTC (`2027-01-01T00:00:00Z`).
    pub created_at: String,
    /// The Scholara version that wrote the backup.
    pub app_version: String,
}

impl BackupManifest {
    fn validate(&self) -> Result<(), BackupError> {
        if self.format != BACKUP_FORMAT {
            return Err(BackupError::Invalid(format!(
                "manifest format is {:?}, not {BACKUP_FORMAT:?} — this is not a Scholara backup",
                self.format
            )));
        }
        if self.version != BACKUP_VERSION {
            return Err(BackupError::Invalid(format!(
                "backup version {} is not supported by this build (it reads version {BACKUP_VERSION}); \
                 restore it with the Scholara version that made it",
                self.version
            )));
        }
        if self.created_at.trim().is_empty() || self.app_version.trim().is_empty() {
            return Err(BackupError::Invalid(
                "manifest is missing created_at or app_version".into(),
            ));
        }
        Ok(())
    }
}

/// What a finished backup holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReport {
    /// The archive that was written.
    pub path: String,
    /// Manifest creation time (ISO 8601 UTC).
    pub created_at: String,
    /// Manifest app version.
    pub app_version: String,
    /// Attachment blobs included.
    pub attachments_included: usize,
    /// Referenced attachment hashes whose files were not on this
    /// device, so the backup could not include them. The papers and
    /// attachment rows are still in the database snapshot.
    pub missing_attachments: Vec<String>,
    /// Whether `settings.json` was included.
    pub settings_included: bool,
    /// Archive size in bytes.
    pub bytes: u64,
}

/// What a finished restore did, including where the safety copies are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    /// The archive that was restored.
    pub path: String,
    /// When the backup was made (ISO 8601 UTC).
    pub created_at: String,
    /// The Scholara version that made the backup.
    pub app_version: String,
    /// Attachment blobs installed into the blob store.
    pub attachments_restored: usize,
    /// Whether settings were replaced from the backup. A backup made
    /// without a settings file leaves current settings untouched.
    pub settings_restored: bool,
    /// Safety copy of the previous library database, beside it.
    pub safety_db: Option<String>,
    /// Safety copy of the previous settings, beside them.
    pub safety_settings: Option<String>,
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// ISO 8601 UTC for a Unix-millis instant, second precision.
///
/// Hand-rolled (civil-from-days) so the backup format needs no date
/// crate for one timestamp.
#[must_use]
pub fn format_iso8601_utc(millis: i64) -> String {
    let seconds = millis.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (
        day_seconds / 3600,
        (day_seconds % 3600) / 60,
        day_seconds % 60,
    );
    // Howard Hinnant's civil_from_days, days since 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// A fresh staging directory under the system temp dir.
fn staging_dir(tag: &str) -> Result<PathBuf, BackupError> {
    let dir = std::env::temp_dir().join(format!(
        "scholara-{tag}-{}-{}",
        std::process::id(),
        ulid::Ulid::new()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| {
        BackupError::Io(std::io::Error::new(
            e.kind(),
            format!("backup io line 183: {e}"),
        ))
    })?;
    Ok(dir)
}

/// A consistent database snapshot plus the blob hashes it references,
/// taken under whatever lock the caller holds. Zipping happens after,
/// outside the lock: blobs are content-addressed and immutable, so the
/// files cannot change under the archive writer.
pub(crate) struct LibrarySnapshot {
    staging: PathBuf,
    db_file: PathBuf,
    blob_hashes: Vec<String>,
}

impl Drop for LibrarySnapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.staging);
    }
}

/// Snapshot `db` (any connection: writer or read-only).
pub(crate) fn snapshot_library(db: &LibraryDb) -> Result<LibrarySnapshot, BackupError> {
    let staging = staging_dir("backup")?;
    let db_file = staging.join("library.sqlite");
    let result = (|| {
        db.vacuum_into(&db_file)?;
        let blob_hashes = db.referenced_blob_hashes()?;
        Ok::<_, BackupError>(blob_hashes)
    })();
    match result {
        Ok(blob_hashes) => Ok(LibrarySnapshot {
            staging,
            db_file,
            blob_hashes,
        }),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(error)
        }
    }
}

/// Write the archive for a snapshot. `storage_root` is the blob store
/// the hashes resolve against; `settings_path` is included when given
/// and present.
pub(crate) fn write_backup_archive(
    snapshot: &LibrarySnapshot,
    storage_root: &Path,
    settings_path: Option<&Path>,
    output: &Path,
    app_version: &str,
) -> Result<BackupReport, BackupError> {
    let manifest = BackupManifest {
        format: BACKUP_FORMAT.into(),
        version: BACKUP_VERSION,
        created_at: format_iso8601_utc(now_millis()),
        app_version: app_version.to_owned(),
    };
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("backup io line 244: {e}"),
            ))
        })?;
    }
    // Write beside the target, then rename over it: a failed backup
    // never leaves a truncated archive where a good one was.
    let tmp_output = output.with_extension(format!("zip.tmp-{}", std::process::id()));
    let write = |tmp_output: &Path| -> Result<(usize, Vec<String>, bool), BackupError> {
        let file = std::fs::File::create(tmp_output)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("manifest.json", options)?;
        zip.write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes())?;
        zip.write_all(b"\n")?;

        zip.start_file("library.sqlite", options)?;
        copy_file_into(&snapshot.db_file, &mut zip)?;

        let mut settings_included = false;
        if let Some(settings) = settings_path
            && settings.is_file()
        {
            zip.start_file("settings.json", options)?;
            copy_file_into(settings, &mut zip)?;
            settings_included = true;
        }

        let mut included = 0;
        let mut missing = Vec::new();
        for hash in &snapshot.blob_hashes {
            let blob = LibraryDb::blob_path(storage_root, hash);
            if blob.is_file() {
                zip.start_file(format!("attachments/{hash}.pdf"), options)?;
                copy_file_into(&blob, &mut zip)?;
                included += 1;
            } else {
                missing.push(hash.clone());
            }
        }
        zip.finish()?;
        Ok((included, missing, settings_included))
    };
    let (included, missing, settings_included) = match write(&tmp_output) {
        Ok(counts) => counts,
        Err(error) => {
            let _ = std::fs::remove_file(&tmp_output);
            return Err(error);
        }
    };
    rename_over(&tmp_output, output).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp_output);
    })?;
    let bytes = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    Ok(BackupReport {
        path: output.display().to_string(),
        created_at: manifest.created_at,
        app_version: manifest.app_version,
        attachments_included: included,
        missing_attachments: missing,
        settings_included,
        bytes,
    })
}

fn copy_file_into<W: Write>(src: &Path, dst: &mut W) -> Result<(), BackupError> {
    let mut file = std::fs::File::open(src).map_err(|e| {
        BackupError::Io(std::io::Error::new(
            e.kind(),
            format!("backup io line 309: {e}"),
        ))
    })?;
    std::io::copy(&mut file, dst)?;
    Ok(())
}

/// Back up the library at `db_path` to `output`.
///
/// Opens the database read-only for the snapshot, so this is safe while
/// the daemon is writing — but when a daemon IS running, prefer the
/// daemon route (`AppEngine::create_backup` over IPC), which snapshots
/// under the writer's lock so the attachment list and the database
/// snapshot are the same instant.
pub fn create_backup(
    db_path: &Path,
    settings_path: Option<&Path>,
    output: &Path,
    app_version: &str,
) -> Result<BackupReport, BackupError> {
    if same_file(db_path, output) {
        return Err(BackupError::Invalid(
            "the backup path is the library file itself".into(),
        ));
    }
    let db = LibraryDb::open_ro(db_path)?;
    let snapshot = snapshot_library(&db)?;
    drop(db);
    write_backup_archive(
        &snapshot,
        &LibraryDb::storage_root_for(db_path),
        settings_path,
        output,
        app_version,
    )
}

/// Whether two paths name the same file (canonical when both exist,
/// lexical absolute comparison otherwise).
fn same_file(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()))
    };
    canonical(a) == canonical(b)
}

/// Read and validate just the manifest of an archive — the cheap check
/// a confirmation prompt shows before a restore is agreed to.
pub fn read_manifest(archive: &Path) -> Result<BackupManifest, BackupError> {
    let file = std::fs::File::open(archive).map_err(|e| {
        BackupError::Io(std::io::Error::new(
            e.kind(),
            format!("backup io line 357: {e}"),
        ))
    })?;
    let mut zip = zip::ZipArchive::new(file)?;
    let mut entry = zip.by_name("manifest.json").map_err(|_| {
        BackupError::Invalid("archive has no manifest.json — not a Scholara backup".into())
    })?;
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|e| {
        BackupError::Io(std::io::Error::new(
            e.kind(),
            format!("backup io line 363: {e}"),
        ))
    })?;
    let manifest: BackupManifest = serde_json::from_str(&text)
        .map_err(|e| BackupError::Invalid(format!("manifest.json does not parse: {e}")))?;
    manifest.validate()?;
    Ok(manifest)
}

/// A validated backup, extracted to staging and ready to install.
/// Dropping it removes the staging directory.
pub struct StagedRestore {
    staging: PathBuf,
    manifest: BackupManifest,
    db_file: PathBuf,
    settings_file: Option<PathBuf>,
    attachments: Vec<(String, PathBuf)>,
}

impl StagedRestore {
    /// The backup's manifest.
    #[must_use]
    pub fn manifest(&self) -> &BackupManifest {
        &self.manifest
    }

    /// The staged database file (the engine parks a read-only handle
    /// on it while swapping its writer connection).
    pub(crate) fn db_file(&self) -> &Path {
        &self.db_file
    }
}

impl Drop for StagedRestore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.staging);
    }
}

/// Extract and fully validate a backup archive without touching the
/// live library: manifest, entry allow-list (no path traversal, no
/// surprises), SQLite integrity, settings JSON, and every attachment's
/// bytes hashing to its content-addressed name.
pub fn stage_restore(archive: &Path) -> Result<StagedRestore, BackupError> {
    let manifest = read_manifest(archive)?;
    let staging = staging_dir("restore")?;
    let result = stage_restore_into(archive, &staging, manifest);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn stage_restore_into(
    archive: &Path,
    staging: &Path,
    manifest: BackupManifest,
) -> Result<StagedRestore, BackupError> {
    let file = std::fs::File::open(archive).map_err(|e| {
        BackupError::Io(std::io::Error::new(
            e.kind(),
            format!("backup io line 419: {e}"),
        ))
    })?;
    let mut zip = zip::ZipArchive::new(file)?;
    let mut seen: Vec<String> = Vec::new();
    let mut db_file = None;
    let mut settings_file = None;
    let mut attachments = Vec::new();

    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry
            .name()
            .map_err(|e| BackupError::Invalid(format!("entry name is not readable: {e}")))?
            .into_owned();
        if seen.contains(&name) {
            return Err(BackupError::Invalid(format!(
                "archive holds {name:?} twice"
            )));
        }
        seen.push(name.clone());
        if entry.is_dir() {
            if name == "attachments/" {
                continue;
            }
            return Err(BackupError::Invalid(format!(
                "unexpected directory {name:?} in backup"
            )));
        }
        let dest = match name.as_str() {
            "manifest.json" => continue, // already validated
            "library.sqlite" => {
                let dest = staging.join("library.sqlite");
                db_file = Some(dest.clone());
                dest
            }
            "settings.json" => {
                let dest = staging.join("settings.json");
                settings_file = Some(dest.clone());
                dest
            }
            _ => {
                let Some(hash) = name
                    .strip_prefix("attachments/")
                    .and_then(|rest| rest.strip_suffix(".pdf"))
                    .filter(|hash| is_blob_hash(hash))
                else {
                    return Err(BackupError::Invalid(format!(
                        "unexpected entry {name:?} in backup"
                    )));
                };
                let dir = staging.join("attachments");
                std::fs::create_dir_all(&dir).map_err(|e| {
                    BackupError::Io(std::io::Error::new(
                        e.kind(),
                        format!("backup io line 469: {e}"),
                    ))
                })?;
                let dest = dir.join(format!("{hash}.pdf"));
                attachments.push((hash.to_owned(), dest.clone()));
                dest
            }
        };
        let mut out = std::fs::File::create(&dest).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("stage create {}: {e}", dest.display()),
            ))
        })?;
        std::io::copy(&mut entry, &mut out).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("stage copy {name} -> {}: {e}", dest.display()),
            ))
        })?;
        out.sync_all().map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("stage sync {}: {e}", dest.display()),
            ))
        })?;
    }

    let Some(db_file) = db_file else {
        return Err(BackupError::Invalid("archive has no library.sqlite".into()));
    };
    // The staged database must be a real, intact Scholara library
    // before it is allowed near the live file.
    let db = LibraryDb::open_ro(&db_file)
        .map_err(|e| BackupError::Invalid(format!("library.sqlite does not open: {e}")))?;
    if !db.quick_check_ok().unwrap_or(false) {
        return Err(BackupError::Invalid(
            "library.sqlite fails SQLite integrity check".into(),
        ));
    }
    // Touch the core tables so a random SQLite file is refused here,
    // not after installation.
    db.trash_count()
        .and_then(|_| db.referenced_blob_hashes().map(|_| ()))
        .map_err(|e| {
            BackupError::Invalid(format!("library.sqlite is not a Scholara library: {e}"))
        })?;
    drop(db);

    if let Some(settings) = &settings_file {
        let text = std::fs::read_to_string(settings).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("backup io line 517: {e}"),
            ))
        })?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| BackupError::Invalid(format!("settings.json does not parse: {e}")))?;
        if !value.is_object() {
            return Err(BackupError::Invalid(
                "settings.json is not a JSON object".into(),
            ));
        }
    }

    for (hash, path) in &attachments {
        let bytes = std::fs::read(path).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("backup io line 528: {e}"),
            ))
        })?;
        let actual = blake3::hash(&bytes).to_hex().to_string();
        if actual != *hash {
            return Err(BackupError::Invalid(format!(
                "attachment {hash}.pdf is corrupt: its bytes hash to {actual}"
            )));
        }
    }

    Ok(StagedRestore {
        staging: staging.to_path_buf(),
        manifest,
        db_file,
        settings_file,
        attachments,
    })
}

/// Timestamped sibling path for a safety copy:
/// `library.pre-restore-20270101T101336Z-<ulid>.sqlite`.
fn safety_path(original: &Path, stamp: &str) -> PathBuf {
    let stem = original
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "library".into());
    let extension = original
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    let name = format!(
        "{stem}.pre-restore-{stamp}-{}{extension}",
        ulid::Ulid::new()
    );
    match original.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(name),
        None => PathBuf::from(name),
    }
}

/// Rename over an existing file on every platform: Windows refuses to
/// rename onto an existing destination, so remove it and retry there.
fn rename_over(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    // Windows: rename onto an existing file is refused, and a just-closed
    // SQLite handle (mmap/WAL) can hold the destination briefly, so retry
    // the remove+rename, then fall back to copying over the destination.
    let mut last = None;
    for attempt in 0..20 {
        match std::fs::rename(tmp, dest) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        if dest.exists() {
            match std::fs::remove_file(dest) {
                Ok(()) => continue,
                Err(e) => last = Some(e),
            }
        }
        if attempt < 19 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    match std::fs::copy(tmp, dest) {
        Ok(_) => {
            let _ = std::fs::remove_file(tmp);
            Ok(())
        }
        Err(_) => Err(last.expect("rename attempted")),
    }
}

fn install_file(src: &Path, dest: &Path) -> Result<(), BackupError> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("backup io line 602: {e}"),
            ))
        })?;
    }
    let tmp = dest.with_extension(format!("restore-tmp-{}", std::process::id()));
    std::fs::copy(src, &tmp).map_err(|e| {
        BackupError::Io(std::io::Error::new(
            e.kind(),
            format!("copy {} -> {}: {e}", src.display(), tmp.display()),
        ))
    })?;
    {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&tmp)
            .map_err(|e| {
                BackupError::Io(std::io::Error::new(
                    e.kind(),
                    format!("backup io line 612: {e}"),
                ))
            })?;
        file.sync_all().map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("backup io line 613: {e}"),
            ))
        })?;
    }
    rename_over(&tmp, dest)
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
        .map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!("install {} -> {}: {e}", tmp.display(), dest.display()),
            ))
        })?;
    Ok(())
}

/// Install a staged, validated restore over the library at `db_path`
/// (and the settings at `settings_path`, when the backup holds any).
///
/// Safety copies of the current database and settings are written
/// beside the originals first and named in the report. Attachment
/// blobs and settings install before the database; the database rename
/// is the commit point. The caller MUST guarantee no writer connection
/// is open on `db_path` (see module docs).
pub fn install_staged_restore(
    staged: &StagedRestore,
    archive: &Path,
    db_path: &Path,
    settings_path: Option<&Path>,
) -> Result<RestoreReport, BackupError> {
    let stamp = format_iso8601_utc(now_millis()).replace(['-', ':'], "");
    let stamp = stamp.trim_end_matches('Z');

    // Safety copies first — before anything is replaced.
    let mut safety_db = None;
    if db_path.is_file() {
        let dest = safety_path(db_path, stamp);
        // A consistent snapshot when the current database opens; a
        // plain copy when it does not (a corrupt library is exactly
        // when a restore matters, and its bytes are still worth keeping).
        let snapshot =
            LibraryDb::open_ro(db_path).and_then(|db| db.vacuum_into(&dest).map(|()| db));
        match snapshot {
            Ok(db) => drop(db),
            Err(_) => {
                let _ = std::fs::remove_file(&dest);
                std::fs::copy(db_path, &dest).map_err(|e| {
                    BackupError::Io(std::io::Error::new(
                        e.kind(),
                        format!(
                            "safety copy db {} -> {}: {e}",
                            db_path.display(),
                            dest.display()
                        ),
                    ))
                })?;
            }
        }
        safety_db = Some(dest.display().to_string());
    }
    let mut safety_settings = None;
    if let Some(settings) = settings_path
        && settings.is_file()
    {
        let dest = safety_path(settings, stamp);
        std::fs::copy(settings, &dest).map_err(|e| {
            BackupError::Io(std::io::Error::new(
                e.kind(),
                format!(
                    "safety copy settings {} -> {}: {e}",
                    settings.display(),
                    dest.display()
                ),
            ))
        })?;
        safety_settings = Some(dest.display().to_string());
    }

    // Attachments: content-addressed, so installing is additive and a
    // blob already present needs no work.
    let storage_root = LibraryDb::storage_root_for(db_path);
    let mut attachments_restored = 0;
    for (hash, src) in &staged.attachments {
        let dest = LibraryDb::blob_path(&storage_root, hash);
        if !dest.is_file() {
            install_file(src, &dest)?;
        }
        attachments_restored += 1;
    }

    // Settings, when the backup carries them. Without them the current
    // settings stay: a library-only backup must not reset preferences.
    let mut settings_restored = false;
    if let (Some(src), Some(dest)) = (&staged.settings_file, settings_path) {
        install_file(src, dest)?;
        settings_restored = true;
    }

    // The database last: drop stale WAL sidecars (they belong to the
    // replaced file and must never replay over the restored one), then
    // rename the staged copy into place.
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", db_path.display()));
        let _ = std::fs::remove_file(sidecar);
    }
    install_file(&staged.db_file, db_path)?;

    Ok(RestoreReport {
        path: archive.display().to_string(),
        created_at: staged.manifest.created_at.clone(),
        app_version: staged.manifest.app_version.clone(),
        attachments_restored,
        settings_restored,
        safety_db,
        safety_settings,
    })
}

/// Validate and restore a backup in one call. The caller MUST guarantee
/// no writer connection is open on `db_path` (see module docs).
pub fn restore_backup(
    archive: &Path,
    db_path: &Path,
    settings_path: Option<&Path>,
) -> Result<RestoreReport, BackupError> {
    if same_file(archive, db_path) {
        return Err(BackupError::Invalid(
            "the backup path is the library file itself".into(),
        ));
    }
    let staged = stage_restore(archive)?;
    install_staged_restore(&staged, archive, db_path, settings_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{Collection, Item, ItemType};

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("scholara-backup-test-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// A library with two papers (one tagged + filed, one trashed), a
    /// collection and an attachment blob; returns (db_path, settings).
    fn seeded_library(dir: &Path) -> (PathBuf, PathBuf, String) {
        let db_path = dir.join("library.sqlite");
        let mut db = LibraryDb::open_rw(&db_path).expect("open");
        let collection = Collection {
            id: ulid::Ulid::new().to_string(),
            name: "Reading list".into(),
            parent_id: None,
        };
        db.upsert_collection(&collection, 1_700_000_000_000)
            .expect("collection");
        let mut paper = Item::new(
            ItemType::JournalArticle,
            "Backup Round Trip",
            1_700_000_000_000,
        )
        .expect("item");
        paper.tags = vec!["backup".into(), "example".into()];
        paper.collections = vec![collection.id.clone()];
        db.insert_item(&paper).expect("insert paper");
        let trashed =
            Item::new(ItemType::Book, "Trashed Example", 1_700_000_000_000).expect("item");
        db.insert_item(&trashed).expect("insert trashed");
        db.delete_item(&trashed.id, 1_700_000_000_100)
            .expect("trash it");

        let src = dir.join("paper.pdf");
        std::fs::write(&src, b"%PDF-1.7 fake example attachment").expect("pdf");
        let (hash, _) = db
            .ingest_blob(&src, &LibraryDb::storage_root_for(&db_path))
            .expect("ingest");
        db.insert_attachment(&paper.id, &hash, "paper.pdf")
            .expect("attach");
        drop(db);

        let settings = dir.join("settings.json");
        std::fs::write(&settings, r#"{"theme":"ink"}"#).expect("settings");
        (db_path, settings, paper.id)
    }

    #[test]
    fn backup_restore_round_trip() {
        let dir = temp_dir();
        let (db_path, settings, paper_id) = seeded_library(&dir);
        let archive = dir.join("backup.zip");

        let report =
            create_backup(&db_path, Some(&settings), &archive, "0.1.0-test").expect("backup");
        assert_eq!(report.attachments_included, 1);
        assert!(report.missing_attachments.is_empty());
        assert!(report.settings_included);
        assert!(report.bytes > 0);
        let manifest = read_manifest(&archive).expect("manifest");
        assert_eq!(manifest.format, "scholara-backup");
        assert_eq!(manifest.version, 1);
        assert_eq!(manifest.app_version, "0.1.0-test");

        // Wipe: a different, empty library and different settings.
        let wipe_dir = dir.join("wiped");
        std::fs::create_dir_all(&wipe_dir).expect("wipe dir");
        let wiped_db = wipe_dir.join("library.sqlite");
        let wiped_settings = wipe_dir.join("settings.json");
        {
            let _db = LibraryDb::open_rw(&wiped_db).expect("empty library");
        }
        std::fs::write(&wiped_settings, r#"{"theme":"parchment"}"#).expect("settings");

        let restored = restore_backup(&archive, &wiped_db, Some(&wiped_settings)).expect("restore");
        assert_eq!(restored.attachments_restored, 1);
        assert!(restored.settings_restored);
        let safety = restored.safety_db.expect("safety copy named");
        assert!(Path::new(&safety).is_file(), "safety db exists: {safety}");
        let safety_settings = restored.safety_settings.expect("safety settings named");
        assert_eq!(
            std::fs::read_to_string(&safety_settings).expect("safety settings"),
            r#"{"theme":"parchment"}"#
        );

        let db = LibraryDb::open_ro(&wiped_db).expect("restored opens");
        let paper = db
            .get_item(&paper_id)
            .expect("query")
            .expect("paper is back");
        assert_eq!(paper.title, "Backup Round Trip");
        assert_eq!(paper.tags, vec!["backup".to_string(), "example".into()]);
        assert_eq!(paper.collections.len(), 1);
        assert_eq!(db.list_collections().expect("collections").len(), 1);
        assert_eq!(db.trash_count().expect("trash"), 1, "trash survives too");
        let attachments = db.list_attachments(&paper_id).expect("attachments");
        assert_eq!(attachments.len(), 1);
        let hash = attachments[0].blob_hash.clone().expect("hash");
        let blob = LibraryDb::blob_path(&LibraryDb::storage_root_for(&wiped_db), &hash);
        assert_eq!(
            std::fs::read(&blob).expect("blob restored"),
            b"%PDF-1.7 fake example attachment"
        );
        assert_eq!(
            std::fs::read_to_string(&wiped_settings).expect("settings restored"),
            r#"{"theme":"ink"}"#
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_refuses_a_non_backup_and_a_future_version() {
        let dir = temp_dir();
        let (db_path, settings, _) = seeded_library(&dir);

        // A plain zip with no manifest.
        let plain = dir.join("plain.zip");
        {
            let file = std::fs::File::create(&plain).expect("create");
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("hello.txt", zip::write::SimpleFileOptions::default())
                .expect("entry");
            zip.write_all(b"hello").expect("write");
            zip.finish().expect("finish");
        }
        assert!(matches!(
            restore_backup(&plain, &db_path, Some(&settings)),
            Err(BackupError::Invalid(_))
        ));

        // A real backup whose manifest claims version 99.
        let archive = dir.join("backup.zip");
        create_backup(&db_path, Some(&settings), &archive, "0.1.0-test").expect("backup");
        let future = dir.join("future.zip");
        {
            let src = std::fs::File::open(&archive).expect("open backup");
            let mut src_zip = zip::ZipArchive::new(src).expect("zip");
            let file = std::fs::File::create(&future).expect("create");
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            for index in 0..src_zip.len() {
                let mut entry = src_zip.by_index(index).expect("entry");
                let name = entry.name().expect("name").into_owned();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).expect("read");
                if name == "manifest.json" {
                    bytes = String::from_utf8(bytes)
                        .expect("utf8")
                        .replace("\"version\": 1", "\"version\": 99")
                        .into_bytes();
                }
                zip.start_file(name, options).expect("start");
                zip.write_all(&bytes).expect("write");
            }
            zip.finish().expect("finish");
        }
        let error =
            restore_backup(&future, &db_path, Some(&settings)).expect_err("future version refused");
        assert!(error.to_string().contains("version 99"), "got: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_refuses_traversal_and_corrupt_attachments() {
        let dir = temp_dir();
        let (db_path, settings, _) = seeded_library(&dir);
        let archive = dir.join("backup.zip");
        create_backup(&db_path, Some(&settings), &archive, "0.1.0-test").expect("backup");

        // Rebuild the archive with one entry tampered with.
        type Tamper<'a> = &'a dyn Fn(&str, Vec<u8>) -> Option<(String, Vec<u8>)>;
        let rebuild = |dest: &Path, tamper: Tamper<'_>| {
            let src = std::fs::File::open(&archive).expect("open backup");
            let mut src_zip = zip::ZipArchive::new(src).expect("zip");
            let file = std::fs::File::create(dest).expect("create");
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            for index in 0..src_zip.len() {
                let mut entry = src_zip.by_index(index).expect("entry");
                let name = entry.name().expect("name").into_owned();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).expect("read");
                if let Some((name, bytes)) = tamper(&name, bytes) {
                    zip.start_file(name, options).expect("start");
                    zip.write_all(&bytes).expect("write");
                }
            }
            zip.finish().expect("finish");
        };

        let traversal = dir.join("traversal.zip");
        rebuild(&traversal, &|name, bytes| {
            if name.starts_with("attachments/") {
                Some(("../evil.pdf".into(), bytes))
            } else {
                Some((name.into(), bytes))
            }
        });
        assert!(matches!(
            restore_backup(&traversal, &db_path, Some(&settings)),
            Err(BackupError::Invalid(_))
        ));
        assert!(!dir.join("evil.pdf").exists());

        let corrupt = dir.join("corrupt.zip");
        rebuild(&corrupt, &|name, bytes| {
            if name.starts_with("attachments/") {
                Some((name.into(), b"tampered".to_vec()))
            } else {
                Some((name.into(), bytes))
            }
        });
        let error = restore_backup(&corrupt, &db_path, Some(&settings))
            .expect_err("corrupt attachment refused");
        assert!(error.to_string().contains("corrupt"), "got: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn iso8601_formatting_matches_known_instants() {
        assert_eq!(format_iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_iso8601_utc(1_700_000_000_000),
            "2023-11-14T22:13:20Z"
        );
        // A leap day.
        assert_eq!(
            format_iso8601_utc(1_709_164_800_000),
            "2024-02-29T00:00:00Z"
        );
    }
}
