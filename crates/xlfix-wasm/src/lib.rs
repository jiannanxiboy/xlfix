//! Single-threaded WASI reactor for the offline worker.
#![cfg(target_arch = "wasm32")]
mod api;
mod host;
