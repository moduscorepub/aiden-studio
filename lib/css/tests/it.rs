//! Every integration test of aiden-css, linked into one binary: one link
//! of the crate and its dependencies instead of one per test file. nextest
//! still runs each test in a process of its own.

mod attr;
mod color;
mod deferred;
mod float;
mod functions;
mod layers;
mod light_dark;
mod material;
mod native;
mod nesting;
mod page;
mod registry;
mod sense;
mod typed;
mod vibrancy;
