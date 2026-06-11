//! Núcleo del spike, expuesto como lib para poder renderizar headless (examples,
//! tests) sin arrancar Tauri ni necesitar display.

pub mod engine;
pub mod export;
pub mod folio;
pub mod hyphen;
pub mod layout;
pub mod opening;
pub mod pdf;
pub mod render;
pub mod running;
pub mod silhouette;
pub mod special;
