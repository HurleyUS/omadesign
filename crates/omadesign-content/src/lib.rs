//! Starter templates, presets, icon shape browser, and Google Fonts catalog.

pub(crate) use omadesign_core::color;
#[cfg(test)]
pub(crate) use omadesign_engine::{compositor, layout_export, project};
pub(crate) use omadesign_engine::{
    document, geom, layout, layout_components, layout_prototype, text,
};

mod phosphor_map;

pub mod google_fonts;
pub mod layout_demo;
pub mod layout_templates;
pub mod presets;
pub mod shape_browser;
pub mod templates;
