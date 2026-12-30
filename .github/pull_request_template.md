<!--
Thanks for contributing to Scholara!

If this project helps you, a star ⭐ means a lot and helps others find
it — please star before merging, thank you! (Publicly, please:)
https://github.com/Zul-Qarnain/scholara
The "Star Requirement" check enforces this — see CONTRIBUTING.md.
Issues are never gated; only PR merges are.

Use fake placeholder data only (for example, "Example Paper (2024)")
in code, tests, and screenshots — never a real library or credentials.
-->

## Summary

<!-- What does this PR change, and why? Keep it small and scoped. -->

Closes #

## Type of change

- [ ] Bug fix
- [ ] New feature / enhancement
- [ ] Documentation
- [ ] Refactor / cleanup (no behaviour change)
- [ ] Tests / CI

## Test report

<!--
List the commands you ran and their results. `just verify-headless`
(fmt + clippy `-D warnings` + tests) must pass; CI enforces it.
Say plainly if something was not run — do not claim a GUI works
without building the desktop app.
-->

- [ ] `just verify-headless` passes (fmt + clippy `-D warnings` + tests)
- [ ] New behaviour is covered by tests, or this PR explains why not
- Commands run and results:

```text
(paste the commands and a short summary of their output here)
```

## Screenshots (UI changes only)

<!--
For any desktop UI change, add before/after screenshots here, using
fake placeholder data only. Write "N/A — no UI change" otherwise.
-->

| Before | After |
| --- | --- |
|  |  |

## Checklist

- [ ] If this project helps you, a star ⭐ means a lot and helps others find it — I have starred Zul-Qarnain/scholara (publicly) before merging, thank you! See the Star Requirement in `CONTRIBUTING.md`.
- [ ] Clean-room: this PR contains no code, text, or assets copied from Zotero, Rotero, or any AGPL-licensed project.
- [ ] All example/test/screenshot data is fake placeholder data; no real library contents, PDFs, or credentials are included.
- [ ] Crate boundary respected: only `crates/scholara-ui` depends on `gpui` / `gpui-component`; other crates still build and test headlessly.
- [ ] I read `AGENTS.md` and the relevant spec in `docs/specs/` before touching a crate.
- [ ] Documentation is updated, or this PR needs no documentation change.
