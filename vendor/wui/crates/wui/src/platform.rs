//! What differs between the system and a browser.

#[cfg(not(target_family = "wasm"))]
#[path = "platform/native.rs"]
mod imp;
#[cfg(target_family = "wasm")]
#[path = "platform/web.rs"]
mod imp;

pub(crate) use imp::*;
