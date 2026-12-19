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
//! * the plain file exchange that predates this module: one JSONL file,
//!   handed over by hand.
//!
//! The op log is the payload in every case: one JSON [`OpLogEntry`] per
//! line, exactly the format the file exchange already used.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use scholara_models::OpLogEntry;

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
        self.ensure_repo()?;
        // Anything of ours that is not committed yet has to be committed
        // before the group's commits can be merged in.
        self.commit("scholara: sync the operation log")?;
        if git(&self.repo, &["fetch", "origin", &self.branch]).is_err() {
            // The group repo has no branch yet: there is nothing to pull.
            return Ok(Vec::new());
        }
        git(&self.repo, &["merge", "--no-edit", "FETCH_HEAD"])?;
        read_op_files(&self.repo.join("ops"))
    }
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
fn batch_file_name(ops: &[OpLogEntry]) -> String {
    let first = ops.first().map(|op| op.hlc.as_str()).unwrap_or("empty");
    format!("{}.jsonl", first.replace([':', '/', '\\'], "-"))
}

/// A batch of ops as JSONL: one op per line.
fn ops_as_jsonl(ops: &[OpLogEntry]) -> Result<String, SyncError> {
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
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let op: OpLogEntry = serde_json::from_str(line).map_err(|e| SyncError::BadFile {
                path: path.display().to_string(),
                msg: format!("line {}: {e}", n + 1),
            })?;
            ops.push(op);
        }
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
}
