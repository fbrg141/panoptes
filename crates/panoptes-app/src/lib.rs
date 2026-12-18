//! Panoptes' window, in GPUI: the shared components, the theme, the app state
//! and the views. The binary in `main.rs` opens the window.

pub mod assets;
pub mod backend;
pub mod ds;
#[cfg(test)]
pub mod fixtures;
pub mod optic;
pub mod project_graph;
pub mod state;
pub mod store;
pub mod theme;
pub mod ui;
pub mod views;
pub mod workspace;
pub mod zoom;
