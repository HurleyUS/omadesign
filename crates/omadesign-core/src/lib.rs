//! Foundational domain primitives shared across Omadesign workspace crates.

pub mod atomic_io;
pub mod color;
pub mod id;
pub mod palette;
#[doc(hidden)]
pub mod preset_file;
pub mod resources;
pub mod selection_space;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
pub mod tools;
