#![forbid(unsafe_code)]

pub mod ble;
pub mod bridge;
pub mod config;
pub mod protocol;

use tracing_subscriber::fmt;
use tracing_subscriber::EnvFilter;

/// Initialise logging; `RUST_LOG` overrides the default `info` level.
pub fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt().with_env_filter(filter).with_target(false).init();
}
