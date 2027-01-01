# Backup and restore

A Scholara backup is **one `.zip` file** holding the whole library:
the database, the device settings, and every attachment file the
library references. It is the format behind **Settings → Backup** in
the desktop app and the `scholara backup` / `scholara restore`
commands, and the same code (`scholara-core::backup`) serves every
shell.

```bash
scholara backup ~/scholara-backup.zip
scholara restore ~/scholara-backup.zip          # explains, changes nothing
scholara restore ~/scholara-backup.zip --yes    # actually restore
```

(`scholara restore <paper-id>` still un-trashes one paper; the
argument is a backup when it is an existing file or a `.zip` path.)

## Archive layout

```text
manifest.json
library.sqlite
settings.json                  (only when a settings file exists)
attachments/<blake3>.pdf       (one per referenced attachment blob)
```

Entries are deflated (pure-Rust flate2 backend). Nothing else may be
in the archive: restore refuses unknown entries, duplicates, and any
path that is not exactly one of the above, so a hand-made zip cannot
smuggle files onto disk through restore.

### `manifest.json`

```json
{
  "format": "scholara-backup",
  "version": 1,
  "created_at": "2027-01-01T10:13:36Z",
  "app_version": "0.1.0-alpha.10"
}
```

| Field | Meaning |
|---|---|
| `format` | Always `"scholara-backup"`. Anything else is refused. |
| `version` | Backup **format** version. This build writes and reads `1`; a newer version is refused with a message naming it, never half-restored. |
| `created_at` | When the backup was made, ISO 8601 UTC. |
| `app_version` | The Scholara version that wrote it, for humans. |

### `library.sqlite`

A consistent snapshot of the library database, taken with SQLite's
`VACUUM INTO`: transactionally consistent (WAL contents included, no
`-wal` sidecar to lose) even while the daemon is writing. Papers,
collections, tags, notes, annotations, the trash, the op log — all of
it, exactly as of the snapshot.

### `settings.json`

The device settings file (theme choice and custom themes, group
connection, update preferences) when it exists. A backup made without
one leaves the current settings untouched on restore — restoring a
library must not silently reset preferences.

### `attachments/`

Attachment files are content-addressed by their BLAKE3 hash, so each
entry is named `attachments/<hash>.pdf` and restore verifies the bytes
really hash to that name before installing anything. Every blob an
attachment references is included — including attachments of trashed
papers, so a restored trash is still restorable. A referenced blob
whose file is not on this device (for example a synced attachment
that was never downloaded) cannot be included; the backup report
lists those hashes under `missing_attachments`, and their papers and
attachment rows are still in the database snapshot.

## Creating a backup

Backup is a read, so it is safe while the daemon runs. When a daemon
*is* running, the CLI and the desktop app route the request through it
(IPC `library.backup.create`): the snapshot is taken under the
writer's lock, so the database and its attachment list are the same
instant. With no daemon, the CLI snapshots read-only itself.

The archive is written to a temporary sibling and renamed over the
target, so a failed backup never truncates a good one.

## Restoring

Restore is staged and validated **before** anything is replaced:

1. The manifest is checked (`format`, supported `version`).
2. The archive is extracted to a staging directory. Unknown or
   duplicate entries and path traversal are refused.
3. The staged database must open, pass SQLite's integrity check, and
   answer Scholara queries; staged settings must parse as a JSON
   object; every attachment's bytes must hash to its name.
4. **Safety copies** of the current library and settings are written
   beside the originals, named
   `library.pre-restore-<timestamp>-<id>.sqlite` and
   `settings.pre-restore-<timestamp>-<id>.json`. The restore report
   names them. They are ordinary files — delete them when you are
   sure, or restore from the safety database by pointing `--db` at it.
5. Attachment blobs install into the blob store (additive: a blob
   already present is left alone), then settings (when the backup
   holds them), then the database last — the database rename is the
   commit point. Stale `-wal`/`-shm` sidecars of the replaced file are
   removed so they can never replay over the restored database.

### The daemon rule

`scholara-d` is the single writer of `library.sqlite`, and restore
replaces that file, so there are exactly two routes:

- **Daemon running** — restore routes through it (IPC
  `library.backup.restore`). The engine closes its writer connection,
  installs the staged files, and reopens on the restored database
  under its lock; other clients keep talking to the same daemon. This
  is the desktop app's route.
- **No daemon** — the CLI installs directly.

`scholara --standalone restore <backup.zip> --yes` while a daemon is
listening is **refused**: `--standalone` claims "I am the only
writer", and restoring beside a live daemon would race it. Drop
`--standalone` to restore through the daemon, or stop the daemon
first.

## What a backup is not

- Not encryption: the archive is a plain zip. Anyone holding it holds
  the library; store it accordingly.
- Not sync: restoring replaces the local library (after the safety
  copies); it does not merge. Group libraries keep merging through
  the op log as usual — a restored library rejoins with its restored
  op log.
- Not a settings export on its own: themes travel individually as
  JSON too — see [THEMES.md](THEMES.md).
