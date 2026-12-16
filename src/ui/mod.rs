//! Shared UI: view model → scene (layout, hit regions) → pixels.
//! It holds no OS calls. Platform presenters only copy the finished pixmap to the screen.
pub mod icons;
pub mod logos;
pub mod renderer;
pub mod scene;
pub mod svgpath;
pub mod text;
pub mod theme;
pub mod view;
