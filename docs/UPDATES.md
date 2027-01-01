# Updates

Every Scholara shell — the desktop app (Linux AppImage, Windows ZIP,
macOS ZIP) and the `scholara` CLI — checks the same place the same
way: the GitHub Releases API for `Zul-Qarnain/scholara`. The logic is
shared (`crates/scholara-core/src/update.rs`, no UI dependencies) so
the desktop and the CLI cannot drift on what "newer" means or which
asset belongs to a machine.

## Rules

- **Never silent.** Nothing downloads or installs on its own. A newer
  release is a banner — *Update available: Scholara vX — Update now /
  Later / Turn off auto-check* — and only **Update now** (desktop) or
  the prompt/`--yes` (CLI) starts a download. The old
  `updates.auto_install` setting is still parsed so old settings
  files load, but it is ignored.
- **Automatic checks: on by default, at most once a day.** One GET to
  `api.github.com/repos/Zul-Qarnain/scholara/releases`. Turn it off
  with the *Automatically check for updates* toggle in Settings, the
  banner's *Turn off auto-check*, or `"check": false` in the
  `updates` object of `settings.json`. Manual checks (Settings →
  *Check for updates*, `scholara update --check`) always work, even
  with automatic checks off. The last check time is persisted as
  `updates.last_check_unix`; a failed/offline attempt still counts,
  so an offline machine is not retried all day.
- **Channel follows the build.** A prerelease build (e.g.
  `0.1.0-alpha.9`) is offered newer prereleases *and* stable
  releases — `alpha.10` reaches `alpha.9` users, and versions compare
  numerically (`alpha.10` > `alpha.9`). A stable build is only
  offered stable releases. Drafts are ignored.
- **The right asset, or none.** The asset is matched strictly by
  shell, OS and arch (desktop: `Scholara-<ver>-x86_64.AppImage`,
  `Scholara-<ver>-windows-x64.zip`, `Scholara-<ver>-macos-arm64.zip`
  / `-macos-x86_64.zip`; CLI: `scholara-v<ver>-linux-x86_64.tar.gz`,
  `-aarch64-unknown-linux-gnu.tar.gz`, `-windows-x86_64.zip`,
  `-macos-aarch64.tar.gz` / `-macos-x86_64.tar.gz`,
  `-aarch64-linux-android.tar.gz` for Termux). Mobile packages and
  checksum sidecars are never offered. If a release has no asset for
  this platform, the release page is offered instead — never a
  wrong-arch file.
- **Verified downloads.** Size and the API's `sha256:` digest are
  checked when GitHub provides them; a mismatch deletes the download
  and installs nothing.
- **Offline is boring.** A failed check is a status line / a plain
  CLI error. Nothing crashes, nothing retries in a loop.

## What "Update now" does, per shell

| Shell | Behaviour |
|---|---|
| Desktop, Linux AppImage | Downloads beside the running AppImage, verifies, keeps a timestamped backup (`<name>.AppImage.bak-<unix>`), replaces in place. Restart waits for the user. If the folder is not writable, falls back to a plain download (below). |
| Desktop, Windows / macOS | Downloads the ZIP to `~/Downloads` (or the per-user cache), reveals it in the file manager, and shows how to finish: quit Scholara, unzip, replace the old folder / `Scholara.app`. A running app cannot replace itself there, so it does not pretend to. |
| CLI (`scholara update`) | Asks first (skip with `--yes`), downloads the CLI archive to `~/Downloads`/cache, verifies, extracts the `scholara` binary, replaces the running executable, keeps `<exe>.bak-<unix>`. Restart `scholara-d` afterwards so the daemon matches. `scholara update --check` only reports. |

"Later" dismisses that version (`updates.dismissed_version`); it is
not offered again until a different version appears. A manual check
overrides an old dismissal.

## Settings

`settings.json` (device-local, never synced), `updates` object:

```json
{
  "updates": {
    "check": true,
    "dismissed_version": "",
    "last_check_unix": 0
  }
}
```

Every field defaults, so settings files from older builds — with no
`updates` object at all, or without `last_check_unix` — load
unchanged, and unknown keys (theme, group, custom themes, anything
newer) are preserved on every save.
