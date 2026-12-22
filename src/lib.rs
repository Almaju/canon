pub mod add;
pub mod ast;
pub mod bindgen;
pub mod checker;
pub mod codegen;
#[cfg(not(target_arch = "wasm32"))]
pub mod compose;
pub mod deps;
pub mod derive;
pub mod doc;
pub mod error;
pub mod formatter;
pub mod install;
pub mod laws;
pub mod lexer;
pub mod loader;
pub mod lsp;
pub mod monomorph;
pub mod parser;
#[cfg(target_arch = "wasm32")]
pub mod playground;
#[cfg(not(target_arch = "wasm32"))]
pub mod runtime;
pub mod specialize;
mod synthesis;
pub mod webhost;
#[cfg(not(target_arch = "wasm32"))]
pub mod window;
#[cfg(test)]
mod zz_convert;
#[cfg(test)]
mod zz_convert2;
