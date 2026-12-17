//! Headless document, vector geometry, typography, layout, compositing,
//! color management, motion, interchange, brushes, brand, and photo engine.

#[cfg(test)]
pub(crate) use omadesign_core::palette;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use omadesign_core::test_support;
pub(crate) use omadesign_core::{atomic_io, color, preset_file, resources, selection_space, tools};
pub(crate) use omadesign_ml::{ml, upscale};
pub(crate) use omadesign_scene3d::scene3d;

pub mod align;
pub mod anim_export;
pub mod artwork_mask;
pub mod boolean;
pub mod brand;
pub mod brushes;
pub mod channels;
pub mod cloud;
pub mod collaboration;
pub mod compositor;
pub mod compound;
pub mod deep_color;
pub mod deform;
pub mod document;
pub mod export;
pub mod filter;
pub mod formats;
pub mod geom;
pub mod gradient;
#[doc(hidden)]
pub mod graphic_styles;
pub mod import;
#[doc(hidden)]
pub mod layer_clipping;
pub mod layout;
pub mod layout_components;
pub mod layout_export;
pub mod layout_images;
pub mod layout_prototype;
pub mod layout_tokens;
#[doc(hidden)]
pub mod linked_styles;
pub mod motion;
pub mod motion_presets;
pub mod outline;
pub mod paint;
pub mod photo;
pub mod project;
pub mod publishing;
pub mod raster;
pub mod screen_export;
pub mod selection_coverage;
pub mod simplify;
pub mod snap;
pub mod source_attachment;
pub mod svg;
pub mod svg_source;
pub mod text;
pub mod text_geometry;
pub mod trace;
pub mod typography;
