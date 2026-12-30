//! `canonc`, and what stands for it in a browser.

#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;

#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;
