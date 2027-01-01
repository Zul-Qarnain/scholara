# Themes

Scholara ships three colour schemes — **Midnight** (blue-slate dark),
**Parchment** (warm paper light) and **Ink** (warm dark) — and lets
you make your own. A theme is plain data, shared by every shell: the
desktop editor (**Settings → Appearance → Custom themes**), the CLI
(`scholara theme …`), and a JSON file you can hand to someone else.

## The theme format

One JSON object: a name, whether the scheme is dark, and one
`#RRGGBB` hex colour for every role the shell paints with.

```json
{
  "name": "Example",
  "is_dark": true,
  "colors": {
    "app_bg": "#0A1018",
    "panel_bg": "#0E1622",
    "bar_bg": "#0B131E",
    "card_bg": "#141D2B",
    "card_active_bg": "#1E2C42",
    "border": "#1D2A3D",
    "text": "#E6EDF7",
    "text_muted": "#8397B0",
    "text_faint": "#5D708A",
    "accent": "#38BDF8",
    "tag_bg": "#153043",
    "tag_text": "#7DD3FC",
    "button_bg": "#1A2637",
    "button_hover_bg": "#24344A",
    "code_bg": "#0B1220",
    "logo_stroke": "#F2E4D4",
    "logo_badge_bg": "#16293B",
    "on_accent": "#06121C"
  }
}
```

Rules, enforced on import and on save:

- Every role is required; unknown roles and unknown top-level keys
  are refused, so a typo fails loudly instead of silently theming
  half the window.
- Colours are exactly `#RRGGBB` (either case on input; stored
  uppercase). `#RGB`, alpha forms and colour names are refused.
- The name is 1–64 characters and must not collide with a built-in
  name or id (`Midnight`, `parchment`, `ink`, any case) — applying a
  theme by name must never be ambiguous.
- `is_dark` drives the light/dark mode of the widget library; set it
  to match the scheme.

The built-ins are expressed in this same format, so
`scholara theme export Ink ink.json` gives you a starting point:
rename it, change colours, import it back.

### Contrast warnings

Importing or editing a theme checks the pairs that decide
readability, using WCAG 2.x contrast ratios:

- `text` on `app_bg` should reach **4.5:1** (AA normal text),
- `accent` on `app_bg` should reach **3:1** (AA large text / UI
  components).

Falling short is a warning, not a refusal — the theme is yours — but
the editor and the CLI both say so, with the measured ratio.

## Where themes live

Custom themes are device preferences, like the theme choice itself:
they live in the settings file (`$XDG_CONFIG_HOME/scholara/settings.json`,
or the platform equivalent), never in `library.sqlite`, so they do not
sync to other devices through the group op log. They do travel in a
[backup](BACKUP.md), because the backup includes the settings file.

```json
{
  "theme": "midnight",
  "custom_themes": [ { "name": "Example", "is_dark": true, "colors": { "…": "…" } } ],
  "active_custom_theme": "Example"
}
```

`theme` keeps naming the last chosen built-in (the fallback), and
`active_custom_theme` is present only while a custom theme is active.
Deleting the active custom theme falls back to that built-in.

## CLI

```bash
scholara theme list                          # built-ins + custom, active marked
scholara theme apply "Example"               # or Midnight / parchment / Ink
scholara theme import example.json           # add/replace, does not apply
scholara theme export "Example" example.json # built-ins export too
scholara theme delete "Example"              # custom only
```

All of these operate on the same settings file the desktop app uses
(`--settings <path>` overrides it, mainly for tests). Unknown keys in
that file — group connection, update preferences, anything a newer
shell adds — are preserved exactly.
