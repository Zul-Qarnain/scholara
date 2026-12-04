# Scholara branding — v0.1.0-alpha.1

Source repo: https://github.com/Zul-Qarnain/scholara
Checked 2026-12-04: Rust, local-first reference manager, Zotero alternative,
headless daemon today, GPUI desktop tomorrow. README says the logo in
`assets/logo.svg` is a temporary placeholder.

## Files

- `scholara-logo-transparent.png` — AI logo, off-white #F9FAFB mark,
  transparent background, 1600x1600 PNG with alpha. Corners alpha = 0, verified.
- `scholara-logo-dark-on-transparent.png` — same mark recoloured #1F2937,
  transparent background, for light docs.
- `scholara-logo.svg` — clean simplified vector, off-white, transparent
  (no background rect). Use this as `assets/logo.svg` in the repo.
- `scholara-logo-dark.svg` — same vector in #1F2937, for light docs.
- `scholara-app-ui-mockup.png` — desktop UI mockup (see below).
- `scholara-logo-ai-original.webp` — AI original, solid background, for reference.

## How transparency was made

AI image generators do not output a transparent background — they paint a
solid one. Here the AI painted #34475E (52,71,94), not the requested #1F2937.
Transparency was added afterwards, two ways:

1. PNG: colour-keyed the solid background to alpha 0 with a feathered edge,
   so the S and its page-fan stay and everything else is transparent.
2. SVG: a vector file with no background rectangle at all — transparent
   by construction, and the only format that stays sharp at 16px favicon size.

The AI mark is very detailed, so it will blur at 16px. The SVG is a
simplified version of the same S-from-open-book idea for that reason.
Use the PNG for large headers, the SVG for the repo / favicon.

## App UI mockup — not a real screenshot

`scholara-app-ui-mockup.png` is a design target for the future GPUI desktop
(Spec 04), not a screenshot of the current build — there is no GUI yet in
v0.1.0-alpha.1. Do not present it as a working app.

Known flaws in the mockup, do not copy them into the real UI:
- It says v0.3.1; the real version is v0.1.0-alpha.1.
- The BibLaTeX citation in the Details pane is clipped on the right edge.
- Typo in that citation: "Adapttion".

Layout it gets right: left Library / Collections / Tags sidebar, centre
paper list with tags, right Details pane with abstract, citation,
Export BibLaTeX, notes and attachments.

## Drop-in for the repo

```
cp scholara-branding/scholara-logo.svg scholara/assets/logo.svg
cp scholara-branding/scholara-app-ui-mockup.png scholara/docs/app-ui-mockup.png
```

Then in README, label the mockup as "UI concept — desktop coming in Spec 04".
