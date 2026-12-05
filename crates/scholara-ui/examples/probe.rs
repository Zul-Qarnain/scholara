//! Layout probe: renders one fixed-size box and one `size_full()` box so a
//! screenshot tells us which sizing mode the window honours.
//!
//! ```text
//! cargo run -p scholara-ui --example probe
//! ```

use gpui::prelude::*;
use gpui::{App, AppContext, Bounds, WindowBounds, div, px, rgb};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> anyhow::Result<()> {
    gpui_platform::application().run(|cx: &mut App| {
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                gpui::Point::default(),
                gpui::size(px(1440.), px(900.)),
            ))),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            cx.new(|_cx| Probe {
                _window: window.window_handle(),
                counter: 0,
            })
        })
        .map_err(|e| anyhow::anyhow!("{e}"))
        .expect("window");
    });
    Ok(())
}

struct Probe {
    _window: gpui::AnyWindowHandle,
    counter: u32,
}

impl Probe {
    /// A helper that returns an opaque `impl IntoElement` instead of `Div`.
    fn opaque_bar(&self) -> impl IntoElement {
        div()
            .w(px(320.))
            .h(px(90.))
            .bg(rgb(0xff00ff))
            .child("OPAQUE HELPER")
    }
}

impl Render for Probe {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x0000ff))
            .flex()
            .flex_col()
            .child(
                div()
                    .size(px(400.))
                    .h(px(200.))
                    .bg(rgb(0xff0000))
                    .child(div().child("FIXED 400x200 RED")),
            )
            .child(div().flex_1().bg(rgb(0x00ff00)).child("FLEX_1 GREEN"))
            .child(
                div()
                    .w(px(300.))
                    .h(px(120.))
                    .bg(rgb(0xffff00))
                    .child("FIXED 300x120 YELLOW"),
            )
            .child(self.opaque_bar())
            .child(format!("COUNTER {}", self.counter))
    }
}
