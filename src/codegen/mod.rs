mod wasm;

pub use wasm::component::{
    extern_is_fused, extern_returns_byte_stream, extern_takes_stream, extern_uses_async_value,
    vendored_resolve, wit_func, WASI_HTTP_CLIENT_SEND,
};
pub use wasm::decode::wit_param_passes;
pub use wasm::generate_wit;
pub use wasm::lowered_externs;
pub use wasm::{generate, generate_library};
#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;
#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;
