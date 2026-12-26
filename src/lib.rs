pub(crate) mod actions;
pub mod agent;
pub mod app;
pub mod cli;
pub mod asset_browser;
mod project_dialogs;
#[doc(hidden)]
pub mod qa_env;
pub mod release_version;
pub mod screen_pick;
pub mod shots;
pub mod telemetry;
pub mod ui;

pub use omadesign_clipboard::clipboard;
pub use omadesign_content::{
    google_fonts, layout_demo, layout_templates, presets, shape_browser, templates,
};
pub(crate) use omadesign_core::preset_file;
#[cfg(test)]
pub(crate) use omadesign_core::test_support;
pub use omadesign_core::{color, palette, resources, tools};
pub use omadesign_engine::{
    align, anim_export, artwork_mask, boolean, brand, brushes, channels, compositor, compound,
    deep_color, deform, document, export, filter, geom, gradient, import, layout,
    layout_components, layout_export, layout_images, layout_prototype, layout_tokens, motion,
    motion_presets, outline, paint, photo, publishing, raster, screen_export, selection_coverage,
    simplify, snap, source_attachment, svg, svg_source, text_geometry, trace,
};
pub(crate) use omadesign_engine::{graphic_styles, linked_styles};
pub use omadesign_ml::{background_removal, ml, upscale};
pub use omadesign_plugins::plugins;
pub use omadesign_scene3d::scene3d;

pub mod cloud {
    pub use omadesign_engine::cloud::*;
    pub mod client;
}

pub mod collaboration {
    pub use omadesign_engine::collaboration::*;
    pub mod transport;
}

pub mod project {
    pub use crate::project_dialogs::{
        dialog_export, dialog_folder, dialog_open, dialog_photo, dialog_place, dialog_save,
    };
    pub use omadesign_engine::project::*;
}

pub mod formats {
    pub(crate) use omadesign_engine::formats::photo_placement;
    pub use omadesign_engine::formats::{
        affinity, cli, decode_image, idml, illustrator, openraster, pdf, psd, svg, write_atomic,
        xcf,
    };

    pub mod raw {
        pub use omadesign_engine::formats::raw::*;

        #[cfg(test)]
        mod qualification {
            #[test]
            #[ignore = "real camera corpus; run via scripts/raw-qualification.mjs"]
            fn raw_camera_corpus() {
                super::run_raw_camera_corpus();
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            #[ignore = "pinned real camera source; scheduled with the strict corpus and shared heavy lock"]
            fn real_camera_active_cancel_keeps_edits_and_immediately_opens_next() {
                let _pool = crate::resources::isolated();
                use sha2::{Digest, Sha256};
                use std::io::Read;
                use std::time::{Duration, Instant};
                fn hash(path: &std::path::Path) -> String {
                    let mut file = std::fs::File::open(path).unwrap();
                    let mut digest = Sha256::new();
                    let mut bytes = [0u8; 65536];
                    loop {
                        let n = file.read(&mut bytes).unwrap();
                        if n == 0 {
                            break;
                        }
                        digest.update(&bytes[..n]);
                    }
                    format!("{:x}", digest.finalize())
                }
                let source = std::path::PathBuf::from(
                    std::env::var_os("OMA_RAW_FIXTURE").expect("OMA_RAW_FIXTURE"),
                );
                let expected =
                    std::env::var("OMA_RAW_SOURCE_SHA256").expect("OMA_RAW_SOURCE_SHA256");
                assert_eq!(expected.len(), 64);
                assert_eq!(hash(&source), expected);
                struct NextSource(super::ScheduledScratch, std::path::PathBuf);
                impl Drop for NextSource {
                    fn drop(&mut self) {
                        let _ = std::fs::remove_file(&self.1);
                        let _ = std::fs::remove_dir(self.0.path());
                    }
                }
                let directory = super::scheduled_scratch("raw-cancel-next").unwrap();
                let next_path = directory.path().join(source.file_name().unwrap());
                let next_source = NextSource(directory, next_path);
                let fixture_storage = super::copy_scheduled_fixture(
                    &source,
                    &next_source.1,
                    next_source.0.path(),
                    &expected,
                )
                .unwrap();
                if fixture_storage.is_none() {
                    std::fs::copy(&source, &next_source.1).unwrap();
                }
                assert_eq!(hash(&next_source.1), expected);
                let started = Instant::now();
                let admitted_before = resources::global().usage().0;
                let mut observations = vec![super::resource_observation("before_open", started)];
                let baseline_cancel = Cancellation::default();
                let photo =
                    crate::photo::PhotoImage::load_cancellable(&source, &baseline_cancel).unwrap();
                let dimensions = photo.dimensions();
                if let Ok(expected_dimensions) = std::env::var("OMA_RAW_EXPECT_DIMENSIONS") {
                    let expected_dimensions = expected_dimensions
                        .split('x')
                        .map(|n| n.parse::<u32>().unwrap())
                        .collect::<Vec<_>>();
                    assert_eq!(
                        expected_dimensions.as_slice(),
                        &[dimensions.0, dimensions.1]
                    );
                }
                let source_samples = photo.raw.as_ref().unwrap().pixels.len();
                assert_eq!(
                    source_samples,
                    dimensions.0 as usize * dimensions.1 as usize * 3
                );
                let admitted_baseline = resources::global().usage().0;
                observations.push(super::resource_observation("baseline_loaded", started));
                let metadata = photo.raw.as_ref().unwrap().metadata.clone();
                let original = photo.raw.as_ref().unwrap().pixels.clone();
                let mut session = crate::app::PhotoSession::new();
                session.import_photo(photo);
                session.images[0].develop.exposure = 0.625;
                let current = session.images[0].develop.clone();
                session.import_file(&source);
                let first = session.import_token(&source).expect("active import owner");
                let opening = Instant::now();
                while !(first.native_active() && first.native_progress() >= 8)
                    && opening.elapsed() < Duration::from_secs(30)
                {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let active = first.native_active();
                let stage = first.native_progress();
                observations.push(super::resource_observation("active_native_cancel", started));
                let cancelled = Instant::now();
                session.cancel_imports();
                let cleared = !session.is_loading();
                session.import_file(&next_source.1);
                let next = session
                    .import_token(&next_source.1)
                    .expect("next import starts immediately");
                let mut next_live_until_completion = !next.is_cancelled();
                while first.native_active() && cancelled.elapsed() < Duration::from_secs(5) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let native_stop = cancelled.elapsed();
                observations.push(super::resource_observation(
                    "cancelled_native_stopped",
                    started,
                ));
                let ctx = eframe::egui::Context::default();
                while session.is_loading() && cancelled.elapsed() < Duration::from_secs(180) {
                    next_live_until_completion &= !next.is_cancelled();
                    session.poll(&ctx);
                    std::thread::sleep(Duration::from_millis(2));
                }
                let next_open = cancelled.elapsed();
                observations.push(super::resource_observation("next_open_finished", started));
                let source_after = hash(&source);
                let source_kept = std::sync::Arc::ptr_eq(
                    &session.images[0].raw.as_ref().unwrap().pixels,
                    &original,
                );
                let kept = session.images[0].develop == current && source_kept;
                let next_accepted = session.images.len() == 2
                    && session.images[1].source.as_ref()
                        == Some(&next_source.1.canonicalize().unwrap())
                    && session.images[1].dimensions() == session.images[0].dimensions()
                    && session.images[1].develop.is_default();
                let admitted_after_next = resources::global().usage().0;
                let loaded_photos = session.images.len();
                let errors = session.import_errors().to_vec();
                let idle = !session.is_loading();
                let requests = [
                    baseline_cancel.native_memory_request(),
                    first.native_memory_request(),
                    next.native_memory_request(),
                ];
                drop(session);
                drop(original);
                let released = Instant::now();
                while resources::global().usage().0 != admitted_before
                    && released.elapsed() < Duration::from_secs(5)
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
                let admitted_after_release = resources::global().usage().0;
                observations.push(super::resource_observation("final_owner_released", started));
                let result = serde_json::json!({"source_before_sha256":expected,"source_after_sha256":source_after,"metadata":metadata,"dimensions":dimensions,"linear_u16_samples":source_samples,"fixture_storage":fixture_storage,"admitted_before_bytes":admitted_before,"admitted_baseline_bytes":admitted_baseline,"admitted_after_next_bytes":admitted_after_next,"admitted_after_final_owner_bytes":admitted_after_release,"native_memory_requests_bytes":requests,"resource_observations":observations,"native_active_at_cancel":active,"native_progress_at_cancel":stage,"native_stop_ms":native_stop.as_secs_f64()*1000.,"next_open_ms":next_open.as_secs_f64()*1000.,"current_edits_and_source_kept":kept,"slots_cleared_immediately":cleared,"next_live_until_completion":next_live_until_completion,"next_native_progress":next.native_progress(),"next_distinct_source_accepted":next_accepted,"completed_owner_cleanup_signalled":next.is_cancelled(),"loaded_photos":loaded_photos,"errors":errors,"proof":"headless actual PhotoSession import/cancel/distinct-path next-open; sampled process-lifetime RSS/HWM is not a decoder-only peak; completed ImportJob drop defensively cancels its token after accepting its result; no native window/device/physical proof"});
                if let Some(path) = std::env::var_os("OMA_RAW_CANCEL_RECEIPT") {
                    use std::io::Write;
                    let path = std::path::PathBuf::from(path);
                    assert!(path.is_absolute() && path.starts_with("/home"));
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)
                        .unwrap();
                    writeln!(file, "{result}").unwrap();
                }
                eprintln!("RAW_CANCEL {result}");
                assert!(active && stage >= 8, "real native stage not observed");
                assert!(
                    native_stop < Duration::from_millis(500),
                    "active native stop took {native_stop:?}"
                );
                assert!(cleared && kept && next_live_until_completion);
                assert!(next_accepted && next.native_progress() > 0);
                assert!(idle);
                assert_eq!(loaded_photos, 2, "stale result must never publish");
                assert!(errors.is_empty());
                if let Ok(expected_memory) = std::env::var("OMA_RAW_EXPECT_NATIVE_MEMORY") {
                    let expected_memory = expected_memory.parse::<u64>().unwrap();
                    assert_eq!(
                        requests, [expected_memory; 3],
                        "the actual decoder route must use its pinned live-buffer bound"
                    );
                }
                assert_eq!(
                    admitted_after_release, admitted_before,
                    "final sample and session owners must release the same pool"
                );
                assert_eq!(hash(&source), expected);
            }
        }
    }

    pub mod suite_qualification {
        pub use omadesign_engine::formats::suite_qualification::*;

        #[cfg(test)]
        mod tests {
            #[test]
            #[ignore = "environment-specific suite qualification: needs node and the pinned fixture cohort; run with --ignored"]
            fn required_public_fixture_cohort() {
                super::run_required_public_fixture_cohort();
            }

            #[test]
            #[ignore = "explicit suite request, no implicit private fixture pass"]
            fn qualification_driver() {
                let request =
                    std::env::var_os("OMA_SUITE_REQUEST").expect("OMA_SUITE_REQUEST required");
                super::qualify(std::path::Path::new(&request)).unwrap();
            }
        }
    }
}

#[cfg(not(test))]
pub use omadesign_engine::text;

#[cfg(test)]
pub mod text {
    pub use omadesign_engine::text::*;

    pub mod svg_type {
        use crate::geom::{Pt, TypeRun};
        pub use omadesign_engine::text::svg_type::*;

        pub(crate) mod bidi_tests;
        pub(crate) mod line_spacing_tests;
        pub(crate) mod metric_tests;
        pub(crate) mod optical_tests;
        pub(crate) mod pair_tests;
        pub(crate) mod scale_tests;
    }
}

#[cfg(not(test))]
pub use omadesign_engine::typography;

#[cfg(test)]
pub mod typography {
    pub use omadesign_engine::typography::*;

    mod tests {
        use super::*;
        use crate::{
            app::Studio,
            color::Rgba,
            document::{Document, Layer, Shape, Style},
            geom::{Geom, Pt, TypeRun},
        };
        use std::{fs, path::PathBuf};

        struct Temp(PathBuf);
        impl Temp {
            fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "omadesign-type-test-{}-{}",
                    std::process::id(),
                    crate::document::next_id()
                ));
                fs::create_dir_all(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fn fonts() -> Vec<PathBuf> {
            crate::text::fonts()
                .iter()
                .filter(|face| face.path.extension().is_some_and(|ext| ext == "ttf"))
                .take(2)
                .map(|face| face.path.clone())
                .collect()
        }

        #[test]
        fn project_fonts_copy_reopen_and_edit_without_an_installed_font_path() {
            // A fresh test process ensures a cached font from the source kit cannot hide
            // a portability bug when the original project folder has been deleted.
            if let Some(path) = std::env::var_os("OMADESIGN_TYPE_REOPEN_TEST") {
                let path = PathBuf::from(path);
                let doc = crate::project::load_from(&path).unwrap();
                let mut studio = Studio::new();
                studio.doc = doc;
                let id = studio.doc.layers[0].kind.shapes().unwrap()[0].id;
                studio.selection = vec![(0, id)];
                let run = match &studio.doc.find_shape(0, id).unwrap().geom {
                    Geom::Text(run) => run,
                    _ => panic!(),
                };
                assert!(
                    run.font.starts_with("omatype:") && crate::text::project_font_loaded(&run.font)
                );
                let old = run.contours.clone();
                studio.patch_type(|run| run.content.push_str(" Ω123"));
                let run = match &studio.doc.find_shape(0, id).unwrap().geom {
                    Geom::Text(run) => run,
                    _ => panic!(),
                };
                assert!(!run.contours.is_empty() && run.contours != old);
                assert_eq!(run.contours, crate::text::shape(run));
                return;
            }
            let temp = Temp::new();
            let source = temp.0.join("source");
            let moved = temp.0.join("moved");
            let kit = add_fonts(&source, &fonts()[..1], None).unwrap();
            let mut studio = Studio::new();
            studio.doc = Document::new("Type travel", 1.0, 1.0, 72.0);
            studio.doc.layers = vec![Layer::vector("Type")];
            let shape = Shape::new(
                Geom::Text(TypeRun {
                    content: "Portable".into(),
                    origin: Pt::new(5.0, 35.0),
                    px: 22.0,
                    ..Default::default()
                }),
                Style {
                    fill: crate::document::Fill::Solid(Rgba::BLACK),
                    ..Default::default()
                },
            );
            let id = shape.id;
            studio.doc.layers[0].kind.shapes_mut().unwrap().push(shape);
            studio.selection = vec![(0, id)];
            studio.apply_project_font(&kit.fonts[0]).unwrap();
            studio.undo();
            assert!(
                matches!(&studio.doc.find_shape(0,id).unwrap().geom, Geom::Text(run) if run.font.is_empty())
            );
            studio.redo();
            let artwork = source.join("artwork.oma");
            crate::project::save_to(&studio.doc, &artwork).unwrap();
            let saved = fs::read_to_string(&artwork).unwrap();
            assert!(saved.contains(&kit.fonts[0].id));
            assert!(!saved.contains(&source.to_string_lossy().to_string()));
            // Removing the role keeps its archived font available to existing artwork.
            let mut without_roles = kit.kit.clone();
            without_roles.roles.clear();
            save(&source, &without_roles, Some(kit.stamp)).unwrap();
            export_copy(&source, &moved).unwrap();
            fs::copy(&artwork, moved.join("artwork.oma")).unwrap();
            fs::remove_dir_all(&source).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "typography::tests::project_fonts_copy_reopen_and_edit_without_an_installed_font_path",
                    "--nocapture",
                ])
                .env("OMADESIGN_TYPE_REOPEN_TEST", moved.join("artwork.oma"))
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "fresh process failed: {stdout}\n{stderr}"
            );
        }
    }
}

#[cfg(test)]
mod layer_clipping_tests;
#[cfg(test)]
mod startup_tests;
#[cfg(test)]
mod workspace_integration_tests;
