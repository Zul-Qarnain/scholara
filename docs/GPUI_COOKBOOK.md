# GPUI Cookbook for Scholara Agents

> **Rule:** Never guess GPUI signatures from memory. Update this file whenever you upgrade `gpui` / `gpui-component`, and copy verified patterns from here.

## Core Modern GPUI Conventions
- State objects are `Entity<T>` (NOT legacy `View<T>` or `Model<T>`).
- `Render::render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement`.
- Trigger re-render after state change with `cx.notify()`.
- Emit events with `cx.emit(MyEvent)` and subscribe with `cx.subscribe(&entity, |this, _, event, cx| { ... })`.
- Spawn async background work with `cx.spawn(async move |this, cx| { ... })` and bridge to `tokio` via channels (`flume` or `tokio::sync::mpsc`).

## Pattern 1: Root Shell with `gpui-component`
```rust
use gpui::*;
use gpui_component::*;

pub struct ScholaraApp {
    // Store lightweight Entity handles, never raw Vec<FullItem>
}

impl Render for ScholaraApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .child("Sidebar")
            .child("Virtualized Library Table / PDF Tabs")
            .child("Inspector / AI Chat")
    }
}
```

## Pattern 2: Headless GPUI Test (`#[gpui::test]`)

Verified against the pinned `gpui-pre 0.3.14` registry source
(`src/test.rs`, `src/app/test_context.rs`) and used by the
`window_tests` module in `crates/scholara-ui/src/app.rs` (issue #15):

- `#[gpui::test]` + `TestAppContext` are behind gpui-pre's
  **`test-support` feature** — downstream crates get neither without
  it. Enable it as a **dev-dependency only**
  (`gpui = { workspace = true, features = ["test-support"] }` under
  `[dev-dependencies]` in `crates/scholara-ui/Cargo.toml`) so the
  release binary links neither the harness nor its proptest stack.
- The test window is a `TestPlatform` window: no display server,
  GPU or PDFium. It runs in the desktop CI job's plain
  `cargo test -p scholara-ui` step, no Xvfb needed.
- `cx.update(gpui_component::init)` before opening the window, then
  `let (view, cx) = cx.add_window_view(|window, cx| …)` gives the
  root entity plus a `VisualTestContext`.
- Background work (the library reload, the palette's debounced
  search) runs on the test dispatcher: `cx.run_until_parked()` to
  drain it, `cx.executor().advance_clock(Duration)` to fire timers.
- Input: `cx.simulate_keystrokes("ctrl-k")` and
  `cx.simulate_input("beta")` dispatch through the real focus/key
  context path — focus an input first if the binding lives in a
  parent key context, as a user would.
- Force a render pass with
  `cx.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); })`
  (the same two calls gpui-component's own tests use).
- Constructing `ScholaraApp` reads/writes settings and can spawn the
  update-check loop: isolate `XDG_CONFIG_HOME` to a temp dir with
  update checks off before opening the window (see
  `isolate_settings` in the tests), and seed a throwaway
  `library.sqlite` with fake papers.

```rust
#[gpui::test]
fn ctrl_k_opens_the_palette(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (app, cx) = cx.add_window_view(|window, cx| {
        ScholaraApp::new(db_path, fonts, None, window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    // assert on entity state: app.update(cx, |app, _| app.modal)
}
```

## Pattern 3: A layout that does not overlap itself
The shell has three panes, a top bar and a set of dialogs. Four rules keep
them from printing over each other (all verified against `gpui-pre 0.3.14`):

- **A fixed-height row with wrapping text prints over the row below it.**
  Give the text `truncate()` — it is `overflow_hidden` + `whitespace_nowrap` +
  an ellipsis — and the row `overflow_hidden()`.
- **A flex child keeps its content width by default**, so a long name pushes
  its neighbours out of the frame. Give the text `min_w(px(0.))` so it is
  allowed to shrink, and the *container* `flex_shrink_0()` when it must hold
  its width (the sidebar and the inspector).
- **`overflow_y_scroll()` only exists on a stateful element.** Call `.id("…")`
  first; without it the method is not found and the crate does not compile.
- **A dialog with a fixed width overflows a narrow window.** Use
  `w_full()` + `max_w(px(560.))`, and `max_h(px(560.))` +
  `overflow_y_scroll()` so a long list cannot print over the frame around it.

## Pattern 4: Lucide icons via `Icon::data`

Sidebar soft-nav glyphs (`▤ ★ ⚙ …`) rendered inconsistently across
platforms. The clean open-source set is Lucide (ISC; SVGs in
`crates/scholara-ui/assets/icons/`, licence alongside). Draw them with
gpui-component 0.11's data path — verified in the pinned source
(`src/icon.rs`):

```rust
use gpui::{Styled, px};
use gpui_component::Icon;

// `Icon::data` copies the bytes; no asset registration
// (`.with_assets(…)`) and no runtime files are needed.
Icon::default().data(svg_bytes).size(px(15.))
```

- Colour is inherited: with no `text_color`, the icon takes the
  surrounding element's text colour, so hover states recolour it like
  text. (`Icon` implements `Styled` + `Sizable` in 0.11.)
- The named `IconName` path instead resolves through the app's
  `AssetSource`; without registering one, icons render blank (debug
  builds warn once per path). `Icon::data` sidesteps that entirely.
- The helper lives in `crates/scholara-ui/src/icons.rs`, one function
  per icon. `⌘K`-style keyboard hints and `−`/`+` zoom labels stay
  text on purpose.
