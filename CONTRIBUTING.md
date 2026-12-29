# Contributing to Scholara

## ⭐ Star Requirement (read this first)

Before your pull request can merge, you must **star this repository**:
[github.com/Zul-Qarnain/scholara](https://github.com/Zul-Qarnain/scholara)
— one click on the ⭐ Star button at the top of the repo page. It really
helps the project, and it is the only "payment" we ask for.

How the gate works:

- When you open, reopen, or push to a PR, the **Star Requirement** check
  verifies that the PR author has starred the repository. If not, the
  check fails, a comment explains what to do, and the PR cannot merge.
- After you star, the check turns green **automatically within
  15 minutes** (starring does not re-run PR checks, so a scheduled job
  re-checks open PRs). Pushing a new commit or reopening the PR re-runs
  it immediately.
- Please star **publicly**. The check can only see public stars (the
  repository's public stargazer list and your public starred list); a
  private star is invisible to it and will keep your PR blocked.
- The repository owner, members, collaborators, and bots (such as
  Dependabot) are exempt. Issues are never gated — only PR merges are.
  PRs are never auto-closed for this; star the repo and the same PR
  becomes mergeable.
- First-time contributors: GitHub may hold the workflow runs on your
  first PR until a maintainer approves them, so the check might not
  appear right away. That does not block you — the scheduled refresh
  still re-checks open PRs and applies the gate, so once you have
  starred publicly the check turns green within about 15 minutes even
  if the PR-triggered run was never approved. (GitHub can delay
  scheduled runs, so treat 15 minutes as typical, not a promise.)

## Finding something to work on

[`docs/FEATURE_GAP.md`](docs/FEATURE_GAP.md) maps where Scholara stands
compared with Zotero — what is done, what is half-built, and what is
missing, with rough impact and effort for each gap. Its "good first
areas" (coloured tags, reading status, the subcollection tree, notes
from annotations, standalone notes, CSL-JSON/CSV import) are small and
self-contained. For anything bigger, open an issue first so we can
agree the shape before you write code. One hard rule from that file:
clean-room only — implement from behaviour and public format specs,
never by copying Zotero or Rotero code, assets, text, or translators.

## Before you code

1. Read [`AGENTS.md`](AGENTS.md) — crate boundaries, RAM discipline, and
   the verification gate are non-negotiable.
2. Read the relevant spec in [`docs/specs/`](docs/specs/) *before*
   touching a crate.
3. `website/` is frozen — do not build or edit any web UI.

## Pull requests

- Small, tested PRs. `just verify-headless` (fmt + clippy `-D warnings`
  + tests) must pass; CI enforces it on Linux, Windows, and macOS.
- Rust edition 2024, `cargo fmt`, tests for new behavior.
- Only `crates/scholara-ui` may depend on `gpui` / `gpui-component`;
  every other crate must build and test headlessly.
