//! Razer Mouse Settings: a small window for Razer mice (tested on the
//! Basilisk V2). The library holds everything that does not need GTK, so it
//! can be tested without a display.
pub mod device;
pub mod dpi_scale;
pub mod hidraw;
pub mod mock;
pub mod models;
pub mod protocol;
pub mod stages;
pub mod window_state;
pub mod worker;
