//! Clean open-source icons: [Lucide](https://lucide.dev) (ISC licence —
//! see `assets/icons/LICENSE-lucide`), embedded as SVG bytes and drawn
//! through gpui-component's `Icon::data`. No asset registration, no
//! runtime files: the bytes travel inside the binary.
//!
//! Colour is inherited from the surrounding element's text colour, so
//! hover states recolour an icon exactly like they recolour text.

use gpui::{Styled, px};
use gpui_component::Icon;

const LIBRARY: &[u8] = include_bytes!("../assets/icons/library.svg");
const STAR: &[u8] = include_bytes!("../assets/icons/star.svg");
const INBOX: &[u8] = include_bytes!("../assets/icons/inbox.svg");
const SETTINGS: &[u8] = include_bytes!("../assets/icons/settings.svg");
const PENCIL: &[u8] = include_bytes!("../assets/icons/pencil.svg");
const X: &[u8] = include_bytes!("../assets/icons/x.svg");
const CHEVRON_RIGHT: &[u8] = include_bytes!("../assets/icons/chevron-right.svg");
const CHEVRON_LEFT: &[u8] = include_bytes!("../assets/icons/chevron-left.svg");
const HIGHLIGHTER: &[u8] = include_bytes!("../assets/icons/highlighter.svg");
const COPY: &[u8] = include_bytes!("../assets/icons/copy.svg");
const TRASH: &[u8] = include_bytes!("../assets/icons/trash.svg");
const SEARCH: &[u8] = include_bytes!("../assets/icons/search.svg");
const DOWNLOAD: &[u8] = include_bytes!("../assets/icons/download.svg");

fn icon(data: &[u8], size: f32) -> Icon {
    Icon::default().data(data).size(px(size))
}

/// All Papers in the sidebar.
pub fn library(size: f32) -> Icon {
    icon(LIBRARY, size)
}

/// Favorites / the star toggle.
pub fn star(size: f32) -> Icon {
    icon(STAR, size)
}

/// Unfiled (the inbox tray) in the sidebar.
pub fn inbox(size: f32) -> Icon {
    icon(INBOX, size)
}

/// The settings gear in the top bar.
pub fn settings(size: f32) -> Icon {
    icon(SETTINGS, size)
}

/// Rename a collection.
pub fn pencil(size: f32) -> Icon {
    icon(PENCIL, size)
}

/// Delete a collection.
pub fn x(size: f32) -> Icon {
    icon(X, size)
}

/// A collection row's leading marker; next page in the PDF reader.
pub fn chevron_right(size: f32) -> Icon {
    icon(CHEVRON_RIGHT, size)
}

/// Previous page in the PDF reader.
pub fn chevron_left(size: f32) -> Icon {
    icon(CHEVRON_LEFT, size)
}

/// Save a highlight in the PDF reader.
pub fn highlighter(size: f32) -> Icon {
    icon(HIGHLIGHTER, size)
}

/// Duplicates in the sidebar (two overlapping squares).
pub fn copy(size: f32) -> Icon {
    icon(COPY, size)
}

/// Trash in the sidebar (a bin; drawn for Scholara, same stroke style).
pub fn trash(size: f32) -> Icon {
    icon(TRASH, size)
}

/// Saved searches in the sidebar (a magnifier; drawn for Scholara,
/// same stroke style as the Lucide set).
pub fn search(size: f32) -> Icon {
    icon(SEARCH, size)
}

/// Automatic updates in Settings and the update banner (an arrow
/// into a tray; drawn for Scholara, same stroke style as the set).
pub fn download(size: f32) -> Icon {
    icon(DOWNLOAD, size)
}
