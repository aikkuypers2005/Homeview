//! End-to-end tests for the device hub: a real hub, driven through its command channel and its
//! phone setup page, talking to local stand-ins for every device and service.
//!
//! All tests live in this one test program so they run side by side; several have to wait for
//! timers inside the hub (see the notes on the individual tests).

#[path = "../common/mod.rs"]
mod common;

mod audio;
mod cameras;
mod climate;
mod lifecycle;
mod lights;
mod setup;
