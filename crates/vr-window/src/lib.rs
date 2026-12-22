//! Window frontend pieces that know nothing about the app: the pixel renderer (a ratatui
//! backend drawing into a 0RGB buffer), the input translation
//! (winit events → crossterm events) and the window runner ([`app`]).

pub mod app;
mod backend;
mod canvas;
pub mod card;
mod font;
pub mod icons;
pub mod input;
mod palette;
mod picture;
mod scale;

pub use backend::{
    CursorShape, DIVIDER_H_HOT, DIVIDER_V_HOT, GridLayout, HOT_LINES, PixelBackend, Preedit,
    cell_width,
};
pub use canvas::{Canvas, PixelRect};
pub use font::{
    CellMetrics, FontConfig, FontError, FontSet, GlyphImage, GlyphStyle, system_font_system,
};
pub use palette::{Palette, Rgb, rgb};
pub use picture::{Picture, PlacedPicture};
