#![windows_subsystem = "windows"]
#[cfg(any(feature = "gp", feature = "femto", feature = "skia"))]
mod shell;

#[cfg(feature = "gp")]
#[path = "gp.rs"]
mod ui;
#[cfg(any(feature = "femto", feature = "skia"))]
#[path = "sl.rs"]
mod ui;
#[cfg(not(any(feature = "gp", feature = "femto", feature = "skia")))]
#[path = "../../excel/desktop/src/ui.rs"]
mod ui;

// Same CLI, input protocol, worker, report, errors and unit test for every renderer.
include!(concat!(env!("OUT_DIR"), "/diagnostics.rs"));
