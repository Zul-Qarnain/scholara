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
```rust
#[gpui::test]
async fn test_command_palette_opens(cx: &mut TestAppContext) {
    // Verify keyboard actions and entity state transitions without a real GPU display
}
```
