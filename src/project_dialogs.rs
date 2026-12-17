//! Native desktop file chooser dialogs for projects, imports, and exports.

use std::path::PathBuf;

pub fn dialog_save(name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("omadesign", &["oma"])
        .set_file_name(if name.ends_with(".oma") {
            name.to_string()
        } else {
            format!("{name}.oma")
        })
        .save_file()
}

const PLACE_EXTS: &[&str] = &[
    "oma",
    "svg",
    "svgz",
    "png",
    "jpg",
    "jpeg",
    "webp",
    "gif",
    "bmp",
    "tif",
    "tiff",
    "pdf",
    "ai",
    "eps",
    "ps",
    "psd",
    "psb",
    "omamotion",
    "gltf",
    "glb",
    "obj",
    "stl",
    "fbx",
    "ora",
    "xcf",
    "af",
    "afdesign",
    "afphoto",
    "afpub",
    "aftemplate",
    "afpackage",
];

fn raw_extensions() -> Vec<String> {
    // Portal glob filters are case-sensitive; cameras normally write uppercase
    // suffixes while edited/downloaded files often use lowercase ones.
    crate::formats::raw::EXTENSIONS
        .iter()
        .flat_map(|extension| [(*extension).to_owned(), extension.to_ascii_uppercase()])
        .collect()
}

fn supported_extensions() -> Vec<String> {
    PLACE_EXTS
        .iter()
        .map(|extension| (*extension).to_owned())
        .chain(raw_extensions())
        .chain(["omaphoto".into(), "OMAPHOTO".into()])
        .collect()
}

pub fn dialog_open() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("All supported", &supported_extensions())
        .add_filter("omadesign", &["oma"])
        .add_filter("Photo settings", &["omaphoto", "OMAPHOTO"])
        .add_filter("Camera RAW", &raw_extensions())
        .add_filter(
            "Layered documents",
            &[
                "psd",
                "psb",
                "ora",
                "xcf",
                "af",
                "afdesign",
                "afphoto",
                "afpub",
                "aftemplate",
                "afpackage",
            ],
        )
        .add_filter(
            "Images",
            &[
                "png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "bmp", "psd", "xcf",
            ],
        )
        .add_filter("Vector", &["svg", "svgz", "pdf", "ai", "eps"])
        .pick_file()
}

pub fn dialog_photo() -> Option<PathBuf> {
    let extensions: Vec<String> = [
        "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "omaphoto",
    ]
    .iter()
    .flat_map(|extension| [(*extension).to_owned(), extension.to_ascii_uppercase()])
    .chain(raw_extensions())
    .collect();
    rfd::FileDialog::new()
        .set_title("Open a photo or saved settings")
        .add_filter("Photos and saved settings", &extensions)
        .add_filter("Photo settings", &["omaphoto", "OMAPHOTO"])
        .add_filter("Camera RAW", &raw_extensions())
        .pick_file()
}

pub fn dialog_place() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Place", &supported_extensions())
        .add_filter("Camera RAW", &raw_extensions())
        .add_filter(
            "Images",
            &[
                "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "psd",
            ],
        )
        .add_filter("Vector", &["svg", "svgz", "pdf", "ai", "eps"])
        .pick_file()
}

pub fn dialog_export(kind: &str, ext: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(kind, &[ext])
        .set_file_name(format!("export.{ext}"))
        .save_file()
}

pub fn dialog_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_folder()
}
