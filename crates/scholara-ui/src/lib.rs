//! The native GPUI desktop app for Scholara.
//!
//! This crate is the ONLY one allowed to depend on `gpui` / `gpui-component`
//! (AGENTS.md §3.1). Every other crate stays headless and compiles without a
//! GPU or windowing dependency.
//!
//! The app never opens `library.sqlite` for writing: `scholara-d` is the
//! single writer, the UI reads through [`library::LibraryStore`] (read-only)
//! and mutations travel over `scholara-ipc`.

pub mod app;
pub mod icons;
pub mod library;
pub mod logo;
pub mod palette;
pub mod pdf;
pub mod settings;
pub mod theme;
pub mod updater;

pub use app::{ScholaraApp, Scope, Workspace};
pub use pdf::{PdfPane, socket_path};
pub use settings::Settings;
pub use theme::{Palette, ThemeId};
