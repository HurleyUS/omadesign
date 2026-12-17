//! Cross-crate integration tests migrated from domain crates during the #486 workspace split.
//! Every test here exercises interactions between lower workspace crates and `app`/`ui`/Layer 4 crates.

mod scene3d_integration {
    use crate::scene3d::{
        Scene,
        model::{self, AlphaMode, CameraProjection, Model, ModelLightKind},
        render::{LinearFrame, View, render},
    };

    fn triangle(color: [f32; 4], alpha: AlphaMode, z: f32) -> Model {
        let mut p = model::Primitive {
            positions: vec![[-1., -1., z], [1., -1., z], [0., 1., z]],
            indices: vec![0, 1, 2],
            material: Some(0),
            ..Default::default()
        };
        p.compute_normals();
        let mut m = model::Material::plain(color, 0., 0.8);
        m.alpha_mode = alpha;
        m.unlit = true;
        Model::single(
            model::Mesh {
                name: "Triangle".into(),
                primitives: vec![p],
            },
            vec![m],
        )
    }

    fn draw(scene: &Scene, time: f64) -> LinearFrame {
        render(scene, View::image(64, 64), time, &mut || true).unwrap()
    }

    fn cube() -> Scene {
        let params = model::prim::PrimParams {
            size: [2.; 3],
            radius: 1.,
            tube: 0.25,
            height: 2.,
            segments: 12,
            rings: 8,
        };
        let mut m = model::prim::model(
            model::prim::PrimitiveKind::Cube,
            &params,
            model::Material::plain([0.8, 0.12, 0.04, 0.7], 0., 0.7),
        );
        m.materials[0].alpha_mode = AlphaMode::Blend;
        m.animations.push(model::Animation {
            name: "Move".into(),
            channels: vec![model::Channel {
                node: 0,
                path: model::ChannelPath::Translation,
                interp: model::Interp::Linear,
                times: vec![0., 1.],
                values: vec![-0.5, 0., 0., 0.5, 0., 0.],
            }],
        });
        let mut s = Scene::default();
        s.add(m, "Cube".into()).unwrap();
        s.objects[0].looped = false;
        s.objects[0].rotation = [22., 35., 0.];
        s
    }

    #[test]
    fn camera_light_node_animation_and_save_reopen_render() {
        let mut m = triangle([0.8, 0.4, 0.1, 1.], AlphaMode::Opaque, 0.);
        m.materials[0].unlit = false;
        m.cameras.push(model::ModelCamera {
            name: "Camera".into(),
            projection: CameraProjection::Perspective {
                yfov: 45_f64.to_radians(),
                aspect: None,
                znear: 0.1,
                zfar: Some(10.),
            },
        });
        m.lights.push(model::ModelLight {
            name: "Key".into(),
            kind: ModelLightKind::Directional,
            color: [1.; 3],
            intensity: 3.,
            range: None,
        });
        m.nodes.push(model::Node {
            translation: [0., 0., 3.],
            camera: Some(0),
            ..Default::default()
        });
        m.nodes.push(model::Node {
            light: Some(0),
            ..Default::default()
        });
        m.roots.extend([1, 2]);
        m.animations.push(model::Animation {
            name: "Move".into(),
            channels: vec![model::Channel {
                node: 0,
                path: model::ChannelPath::Translation,
                interp: model::Interp::Linear,
                times: vec![0., 1.],
                values: vec![-0.5, 0., 0., 0.5, 0., 0.],
            }],
        });
        let mut s = Scene::default();
        s.add(m, "Animated".into()).unwrap();
        s.objects[0].looped = false;
        let a = draw(&s, 0.);
        let b = draw(&s, 1.);
        assert_ne!(a.pixels, b.pixels);
        assert!(a.pixels.iter().any(|p| p[0] > 0.1));
        let mut doc = crate::document::Document::new("3D", 64., 64., 96.);
        doc.layers.clear();
        doc.artboards.clear();
        doc.artboardless = true;
        doc.transparent = true;
        doc.motion.scene3d = Some(s.clone());
        let text = crate::project::encode(&doc).unwrap();
        let reopened = crate::project::decode(&text).unwrap();
        assert_eq!(reopened.motion.scene3d, Some(s));
        let png = crate::anim_export::render_frame(&reopened, 1., 1., true).unwrap();
        assert_eq!(
            image::load_from_memory(&png).unwrap().to_rgba8(),
            image::load_from_memory(&b.png().unwrap())
                .unwrap()
                .to_rgba8()
        );
        let settings = crate::anim_export::AnimSettings {
            scale: 1.,
            fps: 2.,
            start: 0.,
            end: 1.,
            looped: false,
            transparent: true,
        };
        let apng = crate::anim_export::export_animation(
            &reopened,
            crate::anim_export::AnimKind::Apng,
            &settings,
            |_, _| true,
        )
        .unwrap();
        assert!(apng.windows(4).any(|s| s == b"acTL"));
        let mut unlit = reopened.motion.scene3d.clone().unwrap();
        unlit.imported_lights = false;
        unlit.lights.clear();
        unlit.ambient = [0.; 3];
        assert!(draw(&unlit, 0.).pixels.iter().all(|p| p[..3] == [0.; 3]));
    }

    #[test]
    fn full_export_bounds_scene_allocation_before_creating_a_surface() {
        let mut doc = crate::document::Document::new("Oversized", 64., 64., 96.);
        doc.layers.clear();
        doc.width = 1_000_000.;
        doc.height = 1_000_000.;
        doc.motion.scene3d = Some(cube());
        assert!(
            crate::anim_export::render_frame(&doc, 0., 1., true)
                .unwrap_err()
                .contains("ScenePixels")
        );
        assert!(
            crate::compositor::export_png(&doc, 1)
                .unwrap_err()
                .contains("ScenePixels")
        );
        let invalid = LinearFrame {
            width: 1,
            height: 1,
            pixels: vec![[f32::INFINITY, 0., 0., 1.]],
        };
        assert!(invalid.png().unwrap_err().contains("SceneColor"));
    }

    #[test]
    fn independent_output_receipt_and_native_disk_reopen() {
        let s = cube();
        let mut doc = crate::document::Document::new("Craft motion qualification", 96., 64., 96.);
        doc.layers.clear();
        doc.artboards.clear();
        doc.artboardless = true;
        doc.transparent = true;
        doc.motion.scene3d = Some(s);
        let a = crate::anim_export::render_frame(&doc, 0., 1., true).unwrap();
        let b = crate::anim_export::render_frame(&doc, 1., 1., true).unwrap();
        assert_ne!(a, b);
        let output = std::env::var_os("CRAFT_MOTION_QA_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                crate::test_support::scratch(
                    format!("craft-motion-{}", crate::document::next_id()).as_str(),
                )
            });
        assert!(output.starts_with("/home/"));
        std::fs::create_dir_all(&output).unwrap();
        let path = output.join("scene.oma");
        crate::project::save_to(&doc, &path).unwrap();
        let reopened = crate::project::load_from(&path).unwrap();
        assert_eq!(reopened.motion, doc.motion);
        assert_eq!(
            crate::anim_export::render_frame(&reopened, 1., 1., true).unwrap(),
            b
        );
        std::fs::write(output.join("scene-start.png"), &a).unwrap();
        std::fs::write(output.join("scene-end.png"), &b).unwrap();
        std::fs::write(
            output.join("scene.omamotion"),
            crate::motion::compositions::export(&doc).unwrap(),
        )
        .unwrap();
        let settings = crate::anim_export::AnimSettings {
            scale: 1.,
            fps: 4.,
            start: 0.,
            end: 1.,
            looped: true,
            transparent: true,
        };
        let apng = crate::anim_export::export_animation(
            &doc,
            crate::anim_export::AnimKind::Apng,
            &settings,
            |_, _| true,
        )
        .unwrap();
        std::fs::write(output.join("scene-animation.png"), apng).unwrap();
        let decoded = image::load_from_memory(&b).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (96, 64));
        assert!(decoded.pixels().any(|p| p.0[3] > 0 && p.0[3] < 255));
        std::fs::write(
            output.join("receipt.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "width": 96,
                "height": 64,
                "samples": [0, 1],
                "frames_differ": a != b,
                "native_disk_reopen": true,
                "independent_decoder": "image PNG decoder",
                "linear_float_before_encoding": true,
                "physical_or_installed_runtime_proof": false
            }))
            .unwrap(),
        )
        .unwrap();
        if std::env::var_os("CRAFT_MOTION_QA_DIR").is_none() {
            std::fs::remove_dir_all(output).unwrap();
        }
    }
}

mod clipboard_integration {
    use crate::{
        app::Studio,
        clipboard::{ClipboardContent, dimensions, native_bounds},
        document::{Shape, Stroke, Style},
        geom::{Geom, Pt},
    };

    #[test]
    fn clipboard_sized_first_paste_fits_offset_stroked_artwork_and_undo() {
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(-80., 150.),
                size: Pt::new(120., 80.),
                radius: 0.,
            },
            Style {
                fill: crate::document::Fill::None,
                stroke: Some(Stroke {
                    width: 20.,
                    ..Default::default()
                }),
            },
        );
        let payload = format!(
            "omadesign-shapes:{}",
            serde_json::to_string(&vec![shape]).unwrap()
        );
        let dims = dimensions(&ClipboardContent::Text(payload.clone())).unwrap();
        assert_eq!(dims, [140., 100.]);
        let mut studio = Studio::new();
        studio.custom_w = dims[0];
        studio.custom_h = dims[1];
        studio.new_custom();
        let before = crate::project::encode(&studio.doc).unwrap();
        studio.paste_clipboard(Some(&payload));
        let shapes: Vec<_> = studio
            .doc
            .layers
            .iter()
            .flat_map(|l| l.kind.shapes().unwrap_or_default())
            .cloned()
            .collect();
        let bounds = native_bounds(&shapes, &[]).unwrap();
        assert_eq!(bounds.min, Pt::ZERO);
        assert_eq!(bounds.size(), Pt::new(140., 100.));
        studio.undo();
        assert_eq!(crate::project::encode(&studio.doc).unwrap(), before);
    }

    #[test]
    fn huge_blank_canvas_is_rejected_before_allocation_including_artboards() {
        let mut studio = Studio::new();
        let owner = studio.swap_id.clone();
        studio.custom_w = 65535.;
        studio.custom_h = 65535.;
        studio.new_custom();
        assert_eq!(studio.swap_id, owner);
        assert!(studio.status.contains("64 million"));
        assert!(studio.new_canvas_size_valid(65535., 1.));
        assert!(studio.new_canvas_size_valid(8000., 8000.));
        studio.new_doc_artboards = 2;
        assert!(!studio.new_canvas_size_valid(8000., 8000.));
    }
}

mod plugins_integration {
    use crate::{
        document::{Cmd, Document, Layer, Shape, Style},
        geom::{Geom, Pt},
        plugins::{Output, Plugin, inspect, run},
    };
    use std::sync::{Arc, atomic::AtomicBool};

    fn fixture() -> (Document, Vec<(usize, u64)>) {
        let mut doc = Document::new("Plugin test", 320., 240., 72.);
        doc.layers = vec![Layer::vector("Artwork")];
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(20., 20.),
                size: Pt::new(70., 50.),
                radius: 0.,
            },
            Style::default(),
        );
        let id = shape.id;
        doc.layers[0].kind.shapes_mut().unwrap().push(shape);
        (doc, vec![(0, id)])
    }

    fn starter() -> Plugin {
        inspect(&crate::test_support::workspace_root().join("plugins/studio-starter/main.lua"))
            .unwrap()
    }

    fn exec(
        plugin: &Plugin,
        id: &str,
        doc: Document,
        selection: Vec<(usize, u64)>,
    ) -> Result<Output, String> {
        run(
            plugin,
            id,
            doc,
            selection,
            Some(0),
            serde_json::json!({}),
            None,
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn plugin_batch_is_one_undoable_edit_and_roundtrips() {
        let (doc, selection) = fixture();
        let before = serde_json::to_string(&doc).unwrap();
        let out = exec(&starter(), "nudge", doc.clone(), selection.clone()).unwrap();
        let mut studio = crate::app::Studio::new();
        studio.doc = doc;
        studio.history.clear();
        studio.commit(Cmd::Batch(out.commands));
        assert_eq!(studio.history.len(), 1);
        assert_eq!(
            studio
                .doc
                .find_shape(0, selection[0].1)
                .unwrap()
                .geom
                .bbox()
                .min
                .x,
            36.
        );
        let saved = serde_json::to_string(&studio.doc).unwrap();
        let reopened: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            reopened.find_shape(0, selection[0].1).unwrap().geom,
            studio.doc.find_shape(0, selection[0].1).unwrap().geom
        );
        studio.undo();
        assert_eq!(serde_json::to_string(&studio.doc).unwrap(), before);
        studio.redo();
        assert_eq!(serde_json::to_string(&studio.doc).unwrap(), saved);
    }

    #[test]
    fn duotone_on_vectors_bakes_a_filtered_image() {
        let (doc, selection) = fixture();
        let before = crate::compositor::render_export(&doc, 1).unwrap();
        let before = crate::document::Pixels::from_pixmap(&before)
            .unwrap()
            .data
            .to_vec();
        let out = exec(&starter(), "duotone", doc.clone(), selection).unwrap();
        let mut studio = crate::app::Studio::new();
        studio.doc = doc;
        studio.history.clear();
        studio.commit(Cmd::Batch(out.commands));
        let raster = studio
            .doc
            .layers
            .iter()
            .rev()
            .find(|layer| layer.kind.pixels().is_some())
            .expect("duotone adds a raster");
        assert_eq!(raster.name, "Filtered image");
        let data = raster.kind.pixels().unwrap().data.to_vec();
        assert_eq!(data.len(), before.len());
        assert_ne!(data, before);
        assert_eq!(data[3], before[3]);
        let layers = studio.doc.layers.len();
        studio.undo();
        assert_eq!(studio.doc.layers.len(), layers - 1);
        assert!(
            studio
                .doc
                .layers
                .iter()
                .all(|layer| layer.kind.pixels().is_none())
        );
    }
}

mod artwork_mask_integration {
    use crate::{
        color::Rgba,
        document::{Document, Fill, Layer, Shape, Style},
        geom::{Geom, Pt},
    };

    fn reference(source: &str, scale: u32) -> tiny_skia::Pixmap {
        let tree = usvg::Tree::from_str(source, &usvg::Options::default()).unwrap();
        let mut pm = tiny_skia::Pixmap::new(
            (tree.size().width() * scale as f32) as u32,
            (tree.size().height() * scale as f32) as u32,
        )
        .unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale as f32, scale as f32),
            &mut pm.as_mut(),
        );
        pm
    }

    fn matches(actual: &tiny_skia::Pixmap, expected: &tiny_skia::Pixmap, name: &str) {
        assert_eq!(
            (actual.width(), actual.height()),
            (expected.width(), expected.height())
        );
        let mut worst = 0;
        let mut total = 0u64;
        for (a, b) in actual.data().iter().zip(expected.data()) {
            let difference = a.abs_diff(*b);
            worst = worst.max(difference);
            total += u64::from(difference);
        }
        assert!(
            worst <= 5 && total as f64 / (actual.data().len() as f64) < 0.4,
            "{name}: largest channel error {worst}, total {total}"
        );
    }

    fn rectangle(x: f32, y: f32, w: f32, h: f32, color: Rgba) -> Shape {
        Shape::new(
            Geom::Rect {
                origin: Pt::new(x, y),
                size: Pt::new(w, h),
                radius: 0.,
            },
            Style {
                fill: Fill::Solid(color),
                stroke: None,
            },
        )
    }

    #[test]
    fn editor_binding_move_and_release_keep_sources_live_through_undo() {
        let mut studio = crate::app::Studio::new();
        studio.doc = Document::new("Live mask editing", 40., 30., 96.);
        studio.doc.transparent = true;
        let source = rectangle(4., 3., 12., 10., Rgba::BLACK);
        let id = source.id;
        let target = rectangle(0., 0., 40., 30., Rgba::rgb(255, 0, 0));
        let target_id = target.id;
        studio.doc.layers = vec![
            Layer::vector("Source"),
            Layer::vector("Target"),
            Layer::vector("Moved source"),
        ];
        studio.doc.layers[0].kind.shapes_mut().unwrap().push(source);
        studio.doc.layers[1].kind.shapes_mut().unwrap().push(target);
        studio.begin_item_mask(0, Some(id));
        assert!(studio.apply_pending_item_mask(1, Some(target_id)));
        assert!(studio.pending_item_mask.is_none());
        assert!(studio.pixel_sel.is_none());
        assert!(studio.doc.find_shape(1, target_id).unwrap().mask.is_none());
        studio.commit(crate::document::Cmd::MoveShapes {
            from_layer: 0,
            from_index: 0,
            to_layer: 2,
            to_index: 0,
            count: 1,
        });
        assert_eq!(
            studio.doc.find_shape(1, target_id).unwrap().artwork_masks[0]
                .source
                .layer,
            studio.doc.layers[2].id
        );
        assert_eq!(
            crate::compositor::render_export(&studio.doc, 1)
                .unwrap()
                .pixel(8, 8)
                .unwrap()
                .red(),
            255
        );
        studio.undo();
        assert_eq!(
            studio.doc.find_shape(1, target_id).unwrap().artwork_masks[0]
                .source
                .layer,
            studio.doc.layers[0].id
        );
        studio.remove_artwork_masks(1, Some(target_id));
        assert!(studio.doc.mask_sources().is_empty());
        studio.undo();
        assert_eq!(studio.doc.mask_sources().len(), 1);
        studio.redo();
        assert!(studio.doc.mask_sources().is_empty());
    }

    #[test]
    fn rotated_frame_placement_keeps_svg_masks_editable_and_aligned() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><defs><mask id="m" x=".25" y=".25" width=".5" height=".5"><rect width="40" height="30" fill="white"/></mask></defs><rect width="40" height="30" fill="red" mask="url(#m)"/></svg>"##;
        let (doc, _) = crate::formats::svg::read(source, "Masked asset").unwrap();
        for rotation in [0., 0.3] {
            let mut studio = crate::app::Studio::new();
            studio.doc = Document::new("Place", 100., 80., 96.);
            studio.doc.transparent = true;
            studio.doc.layers = vec![Layer::vector("Frames")];
            let mut frame = crate::layout::make_frame(Pt::new(10., 10.), Pt::new(80., 60.));
            frame.style.fill = Fill::None;
            frame.style.stroke = None;
            frame.rotation = rotation;
            let id = frame.id;
            studio.doc.layers[0].kind.shapes_mut().unwrap().push(frame);
            studio
                .place_brand_imported_in_frame(
                    crate::import::Imported::Document(doc.clone()),
                    Pt::new(50., 40.),
                    Some((0, id)),
                )
                .unwrap();
            assert!(!studio.doc.mask_sources().is_empty());
            assert!(
                studio.doc.layers[0]
                    .kind
                    .shapes()
                    .unwrap()
                    .iter()
                    .all(|s| s.mask.is_none() && s.layout.image.is_none())
            );
            let pixels = crate::compositor::render_export(&studio.doc, 1).unwrap();
            assert_eq!(pixels.pixel(50, 40).unwrap().red(), 255);
            assert_eq!(pixels.pixel(33, 40).unwrap().alpha(), 0);
            let svg = crate::svg::export(&studio.doc).unwrap();
            matches(
                &reference(&svg, 1),
                &pixels,
                &format!("placed SVG mask export {rotation}"),
            );
            studio.undo();
            assert!(studio.doc.mask_sources().is_empty());
            studio.redo();
            matches(
                &crate::compositor::render_export(&studio.doc, 1).unwrap(),
                &pixels,
                "placed mask redo",
            );
        }
    }
}

mod channels_spot_integration {
    use crate::channels::spot::*;
    use crate::{
        app::Studio,
        document::{Document, Layer},
    };

    fn studio() -> Studio {
        let mut s = Studio::new();
        s.show_welcome = false;
        s.doc = Document::new("Spot", 4., 1., 72.);
        s.doc.transparent = false;
        s.doc.layers = vec![Layer::raster("Pixels", 4, 1).unwrap()];
        s.active_layer = Some(0);
        s.history.clear();
        s
    }
    fn ink() -> Spot {
        Spot {
            ink: [0., 0.5, 1.],
            solidity: 1.,
        }
    }

    #[test]
    fn craft_spot_channel_from_selection_tints_canvas_and_export_in_one_undo() {
        let mut s = studio();
        s.replace_pixel_selection(
            vec![0, 0, 255, 255],
            crate::app::masking::SelectionSpace {
                w: 4,
                h: 1,
                transform: tiny_skia::Transform::identity(),
            },
        );
        let target = s.capture_channels().unwrap();
        let id = s.add_spot_channel(&target, "", ink()).unwrap();
        assert_eq!(s.history.len(), 1);
        assert_eq!(s.doc.channels[0].name, "Spot 1");
        assert_eq!(s.doc.channels[0].spot, Some(ink()));
        let png = crate::compositor::export_png(&s.doc, 1).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(
            img.get_pixel(0, 0).0,
            [255, 255, 255, 255],
            "uncovered paper stays white"
        );
        assert_eq!(
            img.get_pixel(3, 0).0,
            [0, 128, 255, 255],
            "full ink at its color"
        );
        let target = s.capture_channels().unwrap();
        assert!(
            s.set_channel_spot(
                &target,
                id,
                Some(Spot {
                    solidity: 0.5,
                    ..ink()
                })
            )
            .unwrap()
        );
        let img = image::load_from_memory(&crate::compositor::export_png(&s.doc, 1).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(
            img.get_pixel(3, 0).0,
            [128, 191, 255, 255],
            "half solidity mixes with paper"
        );
        let target = s.capture_channels().unwrap();
        assert!(s.set_channel_spot(&target, id, None).unwrap());
        let img = image::load_from_memory(&crate::compositor::export_png(&s.doc, 1).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(
            img.get_pixel(3, 0).0,
            [255, 255, 255, 255],
            "alpha channels do not tint"
        );
        s.undo();
        s.undo();
        s.undo();
        assert!(s.doc.channels.is_empty());
    }

    #[test]
    fn craft_spot_channel_bumps_feature_37_only_with_spot_and_old_readers_refuse() {
        let mut s = studio();
        let target = s.capture_channels().unwrap();
        let plane = crate::channels::Plane::from_mask(
            &[0, 64, 128, 255],
            4,
            1,
            tiny_skia::Transform::identity(),
            &crate::deep_color::storage::check,
        )
        .unwrap();
        let alpha = s.save_channel(&target, plane, "").unwrap();
        let plain: serde_json::Value =
            serde_json::from_str(&crate::project::encode(&s.doc).unwrap()).unwrap();
        assert_eq!(
            plain["version"], 32,
            "alpha-only files keep the channels version"
        );
        let target = s.capture_channels().unwrap();
        s.set_channel_spot(&target, alpha, Some(ink())).unwrap();
        let encoded = crate::project::encode(&s.doc).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(value["version"], 37);
        let reopened = crate::project::decode(&encoded).unwrap();
        assert_eq!(reopened.channels[0].spot, Some(ink()));
        assert_eq!(crate::project::encode(&reopened).unwrap(), encoded);
        value["version"] = 36.into();
        assert!(
            crate::project::decode(&value.to_string()).is_err(),
            "an underdeclared spot file is refused"
        );
    }

    #[test]
    fn craft_spot_channel_empty_new_channel_is_paintable_and_invalid_ink_refused() {
        let mut s = studio();
        let target = s.capture_channels().unwrap();
        assert!(
            s.add_spot_channel(
                &target,
                "Bad",
                Spot {
                    ink: [2., 0., 0.],
                    solidity: 1.
                }
            )
            .is_err()
        );
        assert!(
            s.add_spot_channel(
                &target,
                "Bad",
                Spot {
                    ink: [0., 0., 0.],
                    solidity: f32::NAN
                }
            )
            .is_err()
        );
        assert!(s.doc.channels.is_empty());
        let id = s.add_spot_channel(&target, "Pantone 300", ink()).unwrap();
        let c = &s.doc.channels[0];
        assert_eq!(
            (c.plane.width, c.plane.height, c.name.as_str()),
            (4, 1, "Pantone 300")
        );
        assert!(c.plane.samples.iter().all(|v| *v == 0.));
        s.select_channel_target(Some(id)).unwrap();
        assert_eq!(
            s.channel_paint_target().map(|c| c.id),
            Some(id),
            "existing channel tools paint spot channels"
        );
        let mut bad = s.doc.channels.clone();
        bad[0].spot = Some(Spot {
            ink: [0., 0., 0.],
            solidity: 3.,
        });
        assert!(crate::channels::validate(&bad).is_err());
    }

    #[test]
    fn craft_spot_channel_pdf_flattens_to_process_with_warning() {
        let mut s = studio();
        s.replace_pixel_selection(
            vec![255; 4],
            crate::app::masking::SelectionSpace {
                w: 4,
                h: 1,
                transform: tiny_skia::Transform::identity(),
            },
        );
        let target = s.capture_channels().unwrap();
        s.add_spot_channel(&target, "", ink()).unwrap();
        let (bytes, warnings) = crate::formats::pdf::write(&s.doc).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("Spot channels were flattened")),
            "{warnings:?}"
        );
        assert_eq!(
            s.doc.channels[0].spot,
            Some(ink()),
            "export never edits the document"
        );
    }
}

mod effects_cache_integration {
    use crate::{
        compositor::effects_cache as ec,
        document::{Layer, Shape},
        geom::{Geom, Pt},
        motion::Pose,
    };
    use std::sync::Arc;
    use tiny_skia::Pixmap;

    #[test]
    fn new_tab_admits_its_working_set_after_a_saturated_large_effect() {
        assert_fresh_working_set(false);
    }

    #[test]
    fn committed_replacement_admits_its_working_set_after_a_saturated_large_effect() {
        assert_fresh_working_set(true);
    }

    fn assert_fresh_working_set(replace: bool) {
        let mut studio = crate::app::Studio::new();
        studio.show_welcome = false;
        studio.doc.layers = vec![Layer::vector("effects")];
        ec::test_clear();
        let old_shape = Shape::new(
            Geom::Rect {
                origin: Pt::ZERO,
                size: Pt::new(4096., (ec::MAX_BYTES / (4096 * 4) - 64) as f32),
                radius: 0.,
            },
            crate::document::Style::default(),
        );
        let bounds = old_shape.world_bbox();
        let first = ec::test_render(&old_shape, Pose::identity(), bounds, || {
            Pixmap::new(4096, (ec::MAX_BYTES / (4096 * 4) - 64) as u32)
        })
        .unwrap();
        let previous = Arc::downgrade(&first);
        for _ in 0..256 {
            let current = ec::test_render(&old_shape, Pose::identity(), bounds, || {
                panic!("old effect must stay hot")
            })
            .unwrap();
            assert!(Arc::ptr_eq(&first, &current));
        }
        drop(first);
        assert_eq!(ec::test_first_frequency(), 255);
        let shapes: Vec<_> = (0..50)
            .map(|index| {
                Shape::new(
                    Geom::Rect {
                        origin: Pt::new(index as f32, 0.),
                        size: Pt::new(512., 512.),
                        radius: 0.,
                    },
                    crate::document::Style::default(),
                )
            })
            .collect();
        if replace {
            studio.doc.layers[0]
                .kind
                .shapes_mut()
                .unwrap()
                .push(old_shape);
            studio.commit(crate::document::Cmd::SetVectorShapes {
                layer: 0,
                before: studio.doc.layers[0].kind.shapes().unwrap().to_vec(),
                after: shapes,
            });
            assert!(studio.dirty);
        } else {
            studio.new_tab();
            assert_eq!(studio.tab_count(), 2);
            studio.doc.layers = vec![Layer::vector("effects")];
            *studio.doc.layers[0].kind.shapes_mut().unwrap() = shapes;
        }
        assert!(
            previous.upgrade().is_some(),
            "activating or editing a document must preserve cached pixels"
        );
        let shapes = studio.doc.layers[0].kind.shapes().unwrap();
        for shape in shapes {
            ec::test_render(shape, Pose::identity(), shape.world_bbox(), || {
                Pixmap::new(512, 512)
            })
            .unwrap();
        }
        assert!(
            previous.upgrade().is_none(),
            "the old large working set must yield immediately"
        );
        for shape in shapes {
            ec::test_render(shape, Pose::identity(), shape.world_bbox(), || {
                panic!("new working set must be cached after its first traversal")
            })
            .unwrap();
        }
        assert!(ec::test_bytes() <= ec::MAX_BYTES);
        ec::test_clear();
    }

    #[test]
    fn playback_ticks_and_gesture_samples_preserve_admission_history() {
        let mut studio = crate::app::Studio::new();
        studio.persona = crate::tools::Persona::Motion;
        studio.playing = true;
        studio.play_clock = 1.;
        studio.playhead = 0.2;
        studio.doc.motion.duration = 10.;
        ec::test_clear();
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::ZERO,
                size: Pt::new(8., 8.),
                radius: 0.,
            },
            crate::document::Style::default(),
        );
        for _ in 0..20 {
            ec::test_render(&shape, Pose::identity(), shape.world_bbox(), || {
                Pixmap::new(8, 8)
            })
            .unwrap();
        }
        let frequency = || ec::test_first_frequency();
        let before = frequency();
        studio.mark_interaction();
        let ctx = eframe::egui::Context::default();
        ctx.begin_pass(eframe::egui::RawInput {
            time: Some(1.1),
            ..Default::default()
        });
        studio.tick_motion(&ctx);
        ctx.end_pass().textures_delta.clear();
        assert!(studio.playhead > 0.2);
        assert_eq!(
            frequency(),
            before,
            "playback and gesture ticks are not document revisions"
        );
        ec::test_clear();
    }

    #[test]
    fn sequential_scene_above_budget_does_not_evict_every_useful_entry() {
        let mut studio = crate::app::Studio::new();
        studio.doc.layers = vec![Layer::vector("edited scene")];
        ec::test_clear();
        let shapes: Vec<_> = (0..(ec::MAX_BYTES / (512 * 512 * 4) + 16))
            .map(|index| {
                Shape::new(
                    Geom::Rect {
                        origin: Pt::new(index as f32, 0.),
                        size: Pt::new(20., 16.),
                        radius: 2.,
                    },
                    crate::document::Style::default(),
                )
            })
            .collect();
        *studio.doc.layers[0].kind.shapes_mut().unwrap() = shapes;
        for shape in studio.doc.layers[0].kind.shapes().unwrap() {
            ec::test_render(shape, Pose::identity(), shape.world_bbox(), || {
                Pixmap::new(512, 512)
            })
            .unwrap();
        }
        for revision in 0..4 {
            if revision > 0 {
                let shape = &studio.doc.layers[0].kind.shapes().unwrap()[0];
                studio.commit(crate::document::Cmd::SetOpacity {
                    layer: 0,
                    id: shape.id,
                    before: shape.opacity,
                    after: 0.9 - revision as f32 * 0.1,
                });
            }
            let mut misses = 0;
            for shape in studio.doc.layers[0].kind.shapes().unwrap() {
                ec::test_render(shape, Pose::identity(), shape.world_bbox(), || {
                    misses += 1;
                    Pixmap::new(512, 512)
                })
                .unwrap();
            }
            assert!(
                misses < 40,
                "revision {revision}: over-budget scene must keep a useful working subset, got {misses} misses"
            );
        }
        assert!(ec::test_bytes() <= ec::MAX_BYTES);
        assert!(ec::test_len() <= ec::MAX_ENTRIES);
        ec::test_clear();
    }
}

mod interaction_cache_integration {
    use crate::{
        color::Rgba,
        compositor::{Draft, View, render_view},
        document::{Document, Fill, Layer, Shape, Style},
        geom::{Geom, Pt},
    };

    fn fixture() -> Document {
        let mut doc = Document::new("interaction", 128., 96., 72.);
        doc.layers.clear();
        for layer_index in 0..3 {
            let mut layer = Layer::vector(format!("Layer {layer_index}"));
            for index in 0..8 {
                let mut shape = Shape::new(
                    Geom::Rect {
                        origin: Pt::new(7.3 + index as f32 * 10., 8.8 + layer_index as f32 * 18.),
                        size: Pt::new(23.7, 21.6),
                        radius: 4.,
                    },
                    Style {
                        fill: Fill::Solid(Rgba::rgb(35 + index * 20, 81, 170)),
                        stroke: None,
                    },
                );
                shape.opacity = 0.73;
                layer.kind.shapes_mut().unwrap().push(shape);
            }
            doc.layers.push(layer);
        }
        doc
    }

    #[test]
    fn unrelated_edit_invalidates_the_backdrop() {
        let mut studio = crate::app::Studio::new();
        studio.doc = fixture();
        let id = studio.doc.layers[2].kind.shapes().unwrap()[2].id;
        studio
            .interaction_render
            .render(
                &studio.doc,
                View::default(),
                128,
                96,
                Draft::none(),
                &[(2, id)],
            )
            .unwrap();
        studio.mark_interaction();
        assert!(studio.interaction_render.has_entry());
        studio.doc.layers[0].visible = false;
        studio.mark();
        assert!(!studio.interaction_render.has_entry());
        let actual = studio
            .interaction_render
            .render(
                &studio.doc,
                View::default(),
                128,
                96,
                Draft::none(),
                &[(2, id)],
            )
            .unwrap();
        assert_eq!(
            actual.data(),
            render_view(&studio.doc, View::default(), 128, 96, Draft::none())
                .unwrap()
                .data()
        );
    }
}

mod surface_cache_integration {
    use crate::{color::Rgba, compositor::surface_cache as sc, filter::FilterStack};
    use std::sync::Arc;
    use tiny_skia::Pixmap;

    fn source(width: u32, height: u32) -> Pixmap {
        let mut pixels = Pixmap::new(width, height).unwrap();
        pixels.fill(Rgba::new(120, 52, 217, 199).to_skia());
        pixels.data_mut()[0..4].copy_from_slice(&[0, 0, 0, 0]);
        pixels
    }

    #[test]
    fn switching_tabs_admits_new_surfaces_after_a_saturated_large_group() {
        assert_fresh_working_set(false);
    }

    #[test]
    fn committed_replacement_admits_new_surfaces_after_a_saturated_large_group() {
        assert_fresh_working_set(true);
    }

    fn assert_fresh_working_set(replace: bool) {
        let mut studio = crate::app::Studio::new();
        studio.show_welcome = false;
        studio.new_tab();
        sc::test_clear();
        // Warm the same group at a small viewport before making its retained
        // input/result total 63 MiB; this avoids copying gigabytes in the test.
        for _ in 0..256 {
            sc::test_render(7, source(8, 8), &FilterStack::default());
        }
        let old = sc::test_render(7, source(4096, 2016), &FilterStack::default());
        let previous = Arc::downgrade(&old);
        drop(old);
        assert_eq!(sc::test_frequency(7), 255);
        let layers: Vec<_> = (1000..1050)
            .map(|id| {
                let mut layer = crate::document::Layer::group("new group");
                layer.id = id;
                layer
            })
            .collect();
        if replace {
            let mut old = crate::document::Layer::group("old group");
            old.id = 7;
            studio.doc.layers = vec![old.clone()];
            let mut commands = vec![crate::document::Cmd::RemoveLayer {
                index: 0,
                layer: old,
            }];
            commands.extend(
                layers
                    .into_iter()
                    .enumerate()
                    .map(|(index, layer)| crate::document::Cmd::AddLayer { index, layer }),
            );
            studio.commit(crate::document::Cmd::Batch(commands));
            assert!(studio.dirty);
        } else {
            studio.switch_tab(0);
            assert_eq!(studio.active_tab, 0);
            studio.doc.layers = layers;
        }
        assert!(
            previous.upgrade().is_some(),
            "activating or editing a document must preserve cached pixels"
        );
        let mut cached = Vec::new();
        for id in 1000..1050 {
            cached.push(Arc::downgrade(&sc::test_render(
                id,
                source(512, 256),
                &FilterStack::default(),
            )));
        }
        assert!(
            previous.upgrade().is_none(),
            "the old large working set must yield immediately"
        );
        for (index, previous) in cached.iter().enumerate() {
            let previous = previous
                .upgrade()
                .expect("new tab must be cached after its first traversal");
            let current = sc::test_render(
                1000 + index as u64,
                source(512, 256),
                &FilterStack::default(),
            );
            assert!(Arc::ptr_eq(&previous, &current));
        }
        assert!(sc::test_bytes() <= sc::MAX_BYTES);
        sc::test_clear();
    }

    #[test]
    fn above_budget_sequential_scene_keeps_a_useful_subset() {
        let mut studio = crate::app::Studio::new();
        studio.doc.layers = (0..40)
            .map(|id| {
                let mut layer = crate::document::Layer::group("edited group");
                layer.id = id;
                layer
            })
            .collect();
        sc::test_clear();
        let mut previous = Vec::new();
        for id in 0..40 {
            previous.push(Arc::downgrade(&sc::test_render(
                id,
                source(512, 512),
                &FilterStack::default(),
            )));
        }
        for revision in 0..4 {
            if revision > 0 {
                let layer = &studio.doc.layers[0];
                studio.commit(crate::document::Cmd::SetLayerMeta {
                    index: 0,
                    name: layer.name.clone(),
                    visible: layer.visible,
                    locked: layer.locked,
                    opacity: 0.9 - revision as f32 * 0.1,
                    blend: layer.blend,
                    before: (
                        layer.name.clone(),
                        layer.visible,
                        layer.locked,
                        layer.opacity,
                        layer.blend,
                    ),
                });
            }
            let mut hits = 0;
            for (id, old) in previous.iter_mut().enumerate() {
                let previous = old.upgrade();
                let pixels = sc::test_render(id as u64, source(512, 512), &FilterStack::default());
                hits +=
                    usize::from(previous.is_some_and(|previous| Arc::ptr_eq(&previous, &pixels)));
                *old = Arc::downgrade(&pixels);
            }
            assert!(
                hits >= 20,
                "revision {revision}: sequential over-budget traversal must retain useful filtered surfaces, got {hits} hits"
            );
        }
        assert!(sc::test_bytes() <= sc::MAX_BYTES);
        assert!(sc::test_len() <= sc::MAX_ENTRIES);
        assert_eq!(sc::test_bytes(), sc::test_sum_bytes());
        sc::test_clear();
    }
}

mod deep_color_export_effects_integration {
    use crate::{
        deep_color::{Depth, cms, has_native},
        document::{Document, Layer, Pixels},
        geom::Pt,
    };

    fn wide_profile() -> Vec<u8> {
        fn s15(v: f64) -> [u8; 4] {
            ((v * 65536.).round() as i32).to_be_bytes()
        }
        let xyz = |v: [f64; 3]| {
            [
                b"XYZ ".as_slice(),
                &[0; 4],
                &s15(v[0]),
                &s15(v[1]),
                &s15(v[2]),
            ]
            .concat()
        };
        let curve = [
            b"curv".as_slice(),
            &[0; 4],
            &1u32.to_be_bytes(),
            &563u16.to_be_bytes(),
            &[0; 2],
        ]
        .concat();
        let text = b"Wide test\0";
        let desc = [
            b"desc".as_slice(),
            &[0; 4],
            &(text.len() as u32).to_be_bytes(),
            text,
            &[0; 8],
            &[0; 3],
            &[0; 67],
        ]
        .concat();
        let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"desc", desc),
            (b"wtpt", xyz([0.9642, 1., 0.8249])),
            (b"rXYZ", xyz([0.6097, 0.3111, 0.0195])),
            (b"gXYZ", xyz([0.2053, 0.6257, 0.0609])),
            (b"bXYZ", xyz([0.1492, 0.0632, 0.7446])),
            (b"rTRC", curve.clone()),
            (b"gTRC", curve.clone()),
            (b"bTRC", curve),
        ];
        let mut offset = 128 + 4 + 12 * tags.len();
        let (mut table, mut data) = ((tags.len() as u32).to_be_bytes().to_vec(), Vec::new());
        for (sig, body) in &tags {
            table.extend(
                [
                    sig.as_slice(),
                    &(offset as u32).to_be_bytes(),
                    &(body.len() as u32).to_be_bytes(),
                ]
                .concat(),
            );
            data.extend(body);
            offset += body.len();
        }
        let mut header = vec![0u8; 128];
        header[0..4].copy_from_slice(&(offset as u32).to_be_bytes());
        header[8..12].copy_from_slice(&0x0210_0000u32.to_be_bytes());
        header[12..16].copy_from_slice(b"mntr");
        header[16..20].copy_from_slice(b"RGB ");
        header[20..24].copy_from_slice(b"XYZ ");
        header[36..40].copy_from_slice(b"acsp");
        for (i, v) in [0.9642, 1., 0.8249].into_iter().enumerate() {
            header[68 + i * 4..72 + i * 4].copy_from_slice(&s15(v));
        }
        [header, table, data].concat()
    }

    fn tagged_photo(depth: Depth) -> Pixels {
        let srgb = include_bytes!("formats/psd/fixtures/srgb-cc0.icc").to_vec();
        let mut pixels = Pixels::from_samples(4, 4, depth, [0.8, 0.4, 0.2, 1.].repeat(16)).unwrap();
        pixels.assign_rgb_profile(srgb, 1).unwrap();
        pixels
    }

    #[test]
    fn placed_photos_take_destination_profile_and_depth() {
        let place = |studio: &mut crate::app::Studio, pixels: Pixels| {
            let mut asset = Document::new("Photo", 4., 4., 72.);
            asset.layers = vec![Layer::placed_raster(
                "Photo",
                pixels,
                Pt::ZERO,
                Pt::new(4., 4.),
            )];
            studio
                .place_imported_at(
                    crate::import::Imported::Document(asset),
                    Pt::new(4., 4.),
                    None,
                )
                .unwrap();
            studio
                .doc
                .layers
                .iter()
                .rev()
                .find_map(|l| l.kind.pixels())
                .unwrap()
                .clone()
        };
        let mut studio = crate::app::Studio::new();
        for depth in [Depth::U8, Depth::U16] {
            assert!(place(&mut studio, tagged_photo(depth)).native.is_none());
        }
        assert!(!has_native(&studio.doc));

        let wide = wide_profile();
        for (doc_depth, photo_depth) in [(Depth::F32, Depth::U16), (Depth::U16, Depth::F32)] {
            studio.doc = Document::new("Deep", 8., 8., 72.);
            studio.doc.color = cms::DocumentColor {
                depth: doc_depth,
                icc_profile: wide.clone(),
                intent: 0,
                ..Default::default()
            };
            let placed = place(&mut studio, tagged_photo(photo_depth));
            let native = placed.native.as_ref().unwrap();
            assert_eq!(
                (native.depth, native.intent, native.icc_profile.as_slice()),
                (doc_depth, 0, wide.as_slice())
            );
        }
    }
}

mod appearance_cache_integration {
    use crate::{
        color::{Blend, Rgba},
        filter::{FilterStack, Fx, GlowSource, appearance::cache as ac},
    };
    use std::sync::Arc;
    use tiny_skia::Pixmap;

    fn source(w: u32, h: u32, color: u8) -> Pixmap {
        let mut pixels = Pixmap::new(w, h).unwrap();
        pixels.fill(Rgba::new(color, 71, 169, 211).to_skia());
        pixels.data_mut()[0..4].fill(0);
        pixels
    }

    fn stack() -> FilterStack {
        FilterStack {
            enabled: true,
            legacy_composite: false,
            items: vec![
                Fx::Shadow {
                    blend: Blend::Overlay,
                    opacity: 0.73,
                    color: Rgba::new(10, 30, 70, 189),
                    dx: 2.5,
                    dy: -1.7,
                    blur: 1.4,
                    spread: 1.,
                    knockout: true,
                },
                Fx::OuterGlow {
                    blend: Blend::Screen,
                    opacity: 0.42,
                    color: Rgba::new(99, 171, 203, 138),
                    blur: 1.6,
                    spread: 1.,
                },
                Fx::InnerShadow {
                    blend: Blend::Multiply,
                    opacity: 0.91,
                    color: Rgba::new(21, 13, 19, 174),
                    dx: -2.,
                    dy: 1.,
                    blur: 1.3,
                    choke: 1.,
                },
                Fx::InnerGlow {
                    blend: Blend::Screen,
                    opacity: 0.82,
                    color: Rgba::new(212, 117, 83, 162),
                    blur: 1.7,
                    choke: 1.,
                    source: GlowSource::Center,
                },
                Fx::InnerGlow {
                    blend: Blend::Overlay,
                    opacity: 0.65,
                    color: Rgba::new(52, 107, 183, 192),
                    blur: 1.5,
                    choke: 0.,
                    source: GlowSource::Edge,
                },
                Fx::ColorOverlay {
                    blend: Blend::Color,
                    opacity: 0.39,
                    color: Rgba::new(121, 207, 31, 149),
                },
            ],
        }
    }

    #[test]
    fn document_edits_reset_admission_without_dropping_appearance_planes() {
        let mut studio = crate::app::Studio::new();
        ac::test_clear();
        let source = source(8, 8, 151);
        let stack = stack();
        let pixels = ac::test_render(&source, &stack);
        for _ in 0..256 {
            ac::test_render(&source, &stack);
        }
        let key = ac::test_key(&source, &stack.items);
        assert_eq!(ac::test_frequency(key), 255);
        studio.commit(crate::document::Cmd::AddLayer {
            index: studio.doc.layers.len(),
            layer: crate::document::Layer::vector("new artwork"),
        });
        assert_eq!(ac::test_frequency(key), 0);
        assert!(Arc::ptr_eq(&pixels, &ac::test_render(&source, &stack)));
        ac::test_clear();
    }
}

mod gradient_integration {
    use crate::{
        color::Rgba,
        document::{Document, Fill, Shape, Stroke, Style},
        geom::{Geom, Pt},
        gradient::{Gradient, GradientKind, GradientStop},
    };

    fn gradient(kind: GradientKind) -> Gradient {
        let mut g = Gradient::new(
            kind,
            Rgba::new(235, 40, 10, 200),
            Rgba::new(10, 50, 230, 255),
        );
        g.stops.insert(
            1,
            GradientStop {
                offset: 0.37,
                color: Rgba::new(30, 220, 90, 128),
            },
        );
        g
    }

    #[test]
    fn swapping_fill_and_stroke_keeps_all_stops_and_undo() {
        let mut studio = crate::app::Studio::new();
        studio.doc = Document::new("Gradient swap", 100., 100., 72.);
        let style = Style {
            fill: Fill::Gradient(gradient(GradientKind::Conic)),
            stroke: Some(Stroke {
                gradient: Some(gradient(GradientKind::Radial)),
                ..Stroke::default()
            }),
        };
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::ZERO,
                size: Pt::new(30., 30.),
                radius: 0.,
            },
            style.clone(),
        );
        let id = shape.id;
        studio.doc.layers[1].kind.shapes_mut().unwrap().push(shape);
        studio.selection = vec![(1, id)];
        studio.style = style.clone();
        studio.swap_fill_stroke();
        let swapped = &studio.doc.find_shape(1, id).unwrap().style;
        assert_eq!(
            swapped.fill.gradient(),
            style.stroke.as_ref().unwrap().gradient
        );
        assert_eq!(
            swapped.stroke.as_ref().unwrap().gradient,
            style.fill.gradient()
        );
        studio.undo();
        assert_eq!(studio.doc.find_shape(1, id).unwrap().style, style);
    }
}

mod layout_solver_integration {
    use crate::{
        geom::{Bounds, Geom, Pt},
        layout::{Sizing, reflow, set_bounds},
    };

    #[test]
    fn responsive_demo_hug_frames_contain_their_wrapped_text() {
        let doc = crate::layout_demo::build();
        let root = doc.layers[0].kind.shapes().unwrap()[0].id;
        for width in [1280.0, 768.0, 375.0] {
            let mut doc = doc.layout_snapshot();
            let frame = doc.find_shape_mut(0, root).unwrap();
            let b = frame.geom.bbox();
            set_bounds(
                &mut frame.geom,
                Bounds::from_min_size(b.min, Pt::new(width, b.height())),
            );
            reflow(&mut doc, 0, root);
            for shape in doc.layers[0].kind.shapes().unwrap() {
                if shape.layout.height != Sizing::Hug || !matches!(shape.geom, Geom::Text(_)) {
                    continue;
                }
                let Some(parent) = shape.layout.parent.and_then(|id| doc.find_shape(0, id)) else {
                    continue;
                };
                if parent.layout.height != Sizing::Hug {
                    continue;
                }
                let child = shape.geom.bbox();
                let parent_bounds = parent.geom.bbox();
                assert!(
                    child.max.y <= parent_bounds.max.y + 0.1,
                    "{width}px: {} bottom {} exceeds {} bottom {}",
                    shape.name,
                    child.max.y,
                    parent.name,
                    parent_bounds.max.y
                );
            }
        }
    }
}

mod layout_export_depth_integration {
    use crate::{
        document::{Document, Fill, Layer, Shape, Style},
        geom::{Geom, Pt},
        layout::{LayoutBreakpoint, Sizing, StackAxis, make_frame},
        layout_export::*,
        layout_prototype::{Interaction, PrototypeAction as Action, Transition, Trigger},
    };

    fn interaction(action: Action) -> Interaction {
        Interaction {
            action,
            trigger: Trigger::Click,
            transition: Transition::Instant,
            duration_ms: 0,
        }
    }

    fn button(
        doc: &mut Document,
        layer: usize,
        parent: u64,
        name: &str,
        action: Action,
        x: f32,
        y: f32,
    ) -> u64 {
        let mut node = crate::document::Shape::new(
            Geom::Rect {
                origin: Pt::new(x, y),
                size: Pt::new(72., 24.),
                radius: 0.,
            },
            Style::default(),
        );
        node.name = name.into();
        node.layout.parent = Some(parent);
        node.layout.interactions.push(interaction(action));
        let id = node.id;
        doc.layers[layer].kind.shapes_mut().unwrap().push(node);
        id
    }

    fn graph() -> (Document, u64, u64, u64, u64) {
        let mut doc = Document::new("Prototype C/L/P/V", 600., 400., 96.);
        doc.layers = vec![
            Layer::vector("A"),
            Layer::vector("B"),
            Layer::vector("Overlays"),
        ];
        let mut a = make_frame(Pt::ZERO, Pt::new(600., 400.));
        a.name = "Screen A".into();
        let mut b = make_frame(Pt::new(700., 0.), Pt::new(600., 400.));
        b.name = "Screen B".into();
        let mut o1 = make_frame(Pt::new(0., 500.), Pt::new(240., 160.));
        o1.name = "Overlay one".into();
        let mut o2 = make_frame(Pt::new(300., 500.), Pt::new(160., 100.));
        o2.name = "Overlay two".into();
        let ids = (a.id, b.id, o1.id, o2.id);
        doc.layers[0].kind.shapes_mut().unwrap().push(a);
        doc.layers[1].kind.shapes_mut().unwrap().push(b);
        doc.layers[2].kind.shapes_mut().unwrap().extend([o1, o2]);
        let go = button(
            &mut doc,
            0,
            ids.0,
            "Go B",
            Action::Navigate { target: ids.1 },
            10.,
            10.,
        );
        doc.find_shape_mut(0, go).unwrap().layout.interactions[0].transition =
            Transition::SlideLeft;
        doc.find_shape_mut(0, go).unwrap().layout.interactions[0].duration_ms = 5000;
        button(
            &mut doc,
            0,
            ids.0,
            "Open one",
            Action::OpenOverlay { target: ids.2 },
            10.,
            50.,
        );
        button(
            &mut doc,
            0,
            ids.0,
            "Self",
            Action::Navigate { target: ids.0 },
            10.,
            90.,
        );
        button(&mut doc, 1, ids.1, "Back A", Action::Back, 710., 10.);
        button(&mut doc, 0, ids.0, "Back root", Action::Back, 10., 130.);
        button(
            &mut doc,
            2,
            ids.2,
            "Open two",
            Action::OpenOverlay { target: ids.3 },
            10.,
            510.,
        );
        button(
            &mut doc,
            2,
            ids.2,
            "Close one",
            Action::CloseOverlay,
            10.,
            550.,
        );
        button(&mut doc, 2, ids.3, "Back one", Action::Back, 310., 510.);
        let mut private = make_frame(Pt::new(900., 900.), Pt::new(100., 100.));
        private.name = "PRIVATE SECRET".into();
        doc.layers[2].kind.shapes_mut().unwrap().push(private);
        (doc, ids.0, ids.1, ids.2, ids.3)
    }

    #[test]
    fn native_present_navigation_changes_canvas_size_without_flattening_transition() {
        let (mut doc, a, b, _, _) = graph();
        if let Geom::Rect { size, .. } = &mut doc.find_shape_mut(1, b).unwrap().geom {
            size.y = 220.;
        }
        let go = doc.layers[0]
            .kind
            .shapes()
            .unwrap()
            .iter()
            .find(|s| s.name == "Go B")
            .unwrap()
            .id;
        let mut state = crate::layout_prototype::PrototypeState::default();
        state.start(&doc, a).unwrap();
        let (_, before) = crate::ui::layout_presentation(&doc, &state, 600.).unwrap();
        assert!(state.activate(&doc, go, Trigger::Click).unwrap());
        let (_, after) = crate::ui::layout_presentation(&doc, &state, 600.).unwrap();
        assert_eq!((before.width, before.height), (600., 400.));
        assert_eq!((after.width, after.height), (600., 220.));
        assert_eq!(state.last_transition, Transition::SlideLeft);
        assert_eq!(state.duration_ms, 5000);
        if let Ok(directory) = std::env::var("OMADESIGN_LAYOUT_PROOF") {
            let path = std::path::Path::new(&directory);
            std::fs::write(
                path.join("transition.html"),
                export_html(&doc, 0, a).unwrap(),
            )
            .unwrap();
            std::fs::write(path.join("transition-expected.json"), serde_json::json!({
                "kind":"actual native Present materialized canvas sizes; native UI stretches old texture into new canvas rectangle",
                "before":[before.width,before.height],"after":[after.width,after.height],
                "transition":"SlideLeft","duration":5000
            }).to_string()).unwrap();
        }
    }

    #[test]
    fn native_present_canvas_clips_an_oversized_overlay_without_changing_the_document() {
        let (mut doc, a, b, overlay, _) = graph();
        crate::layout::set_bounds(
            &mut doc.find_shape_mut(2, overlay).unwrap().geom,
            crate::geom::Bounds::from_min_size(Pt::new(0., 500.), Pt::new(800., 160.)),
        );
        let outside = button(
            &mut doc,
            2,
            overlay,
            "Outside canvas",
            Action::Navigate { target: b },
            700.,
            510.,
        );
        doc.find_shape_mut(2, outside).unwrap().style.fill =
            Fill::Solid(crate::color::Rgba::from_hex(0xfa00dd));
        let doc = crate::project::decode(&crate::project::encode(&doc).unwrap()).unwrap();
        let before = crate::project::encode(&doc).unwrap();
        let open = doc.layers[0]
            .kind
            .shapes()
            .unwrap()
            .iter()
            .find(|s| s.name == "Open one")
            .unwrap()
            .id;
        let mut state = crate::layout_prototype::PrototypeState::default();
        state.start(&doc, a).unwrap();
        state.activate(&doc, open, Trigger::Click).unwrap();
        let (_, canvas) = crate::ui::layout_presentation(&doc, &state, 600.).unwrap();
        assert_eq!((canvas.width, canvas.height), (600., 400.));
        let pixels = crate::compositor::render_export(&canvas, 1).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (600, 400));
        let outside_bounds = canvas
            .layers
            .iter()
            .filter_map(|layer| layer.kind.shapes())
            .flatten()
            .find(|shape| shape.id == outside)
            .unwrap()
            .geom
            .bbox();
        assert!(outside_bounds.min.x >= pixels.width() as f32);
        let outside_sentinel_pixels = pixels
            .pixels()
            .iter()
            .filter(|p| p.red() == 250 && p.green() == 0 && p.blue() == 221)
            .count();
        assert_eq!(outside_sentinel_pixels, 0);
        assert_eq!(before, crate::project::encode(&doc).unwrap());
        if let Ok(directory) = std::env::var("OMADESIGN_LAYOUT_PROOF") {
            let path = std::path::Path::new(&directory);
            std::fs::write(
                path.join("wide-overlay.html"),
                export_html(&doc, 0, a).unwrap(),
            )
            .unwrap();
            std::fs::write(path.join("headless-present.json"),serde_json::json!({"kind":"actual native Present materialization and CPU compositor; not visible native or physical acceptance","canvas":{"width":canvas.width,"height":canvas.height},"overlays":state.overlays,"outside":outside,"outsideArtworkX":outside_bounds.min.x,"outsideSentinelPixelCount":outside_sentinel_pixels,"sourceUnchanged":true}).to_string()).unwrap();
        }
    }

    #[test]
    fn conflicting_variant_rules_are_scoped_to_emitted_state_and_export_deterministically() {
        let (mut doc, a, _, _, _) = graph();
        let mut main = make_frame(Pt::new(0., 1000.), Pt::new(180., 80.));
        main.layout.stack = Some(crate::layout::AutoStack::default());
        main.layout.breakpoints.push(LayoutBreakpoint {
            max_width: 600.,
            gap: Some(7.),
            ..Default::default()
        });
        let mid = main.id;
        doc.layers[2].kind.shapes_mut().unwrap().push(main);
        let mut label = Shape::new(
            Geom::Text(crate::geom::TypeRun {
                content: "Café Ω".into(),
                px: 26.,
                font: concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/assets/fonts/EBGaramond.ttf"
                )
                .into(),
                origin: Pt::new(10., 1030.),
                ..Default::default()
            }),
            Style::default(),
        );
        let label_id = label.id;
        label.name = "Responsive label".into();
        label.layout.parent = Some(mid);
        label.layout.width = Sizing::Hug;
        label.layout.height = Sizing::Hug;
        label.layout.breakpoints = vec![LayoutBreakpoint {
            max_width: 600.,
            text_size: Some(22.),
            ..Default::default()
        }];
        crate::text::fill_contours(&mut label.geom);
        doc.layers[2].kind.shapes_mut().unwrap().push(label);
        crate::layout_components::make_component(&mut doc, 2, mid).unwrap();
        let v1 =
            crate::layout_components::add_variant(&mut doc, mid, "Compact", Pt::new(250., 1000.))
                .unwrap();
        let v2 = crate::layout_components::add_variant(&mut doc, mid, "Wide", Pt::new(500., 1000.))
            .unwrap();
        for (id, gap, axis) in [
            (v1, 31., StackAxis::Horizontal),
            (v2, 53., StackAxis::Vertical),
        ] {
            let shape = doc.find_shape_mut(2, id).unwrap();
            shape.layout.breakpoints = vec![LayoutBreakpoint {
                max_width: 600.,
                gap: Some(gap),
                direction: Some(axis),
                ..Default::default()
            }];
        }
        for (variant, px) in [(v1, 18.), (v2, 34.)] {
            let target = crate::layout::descendants(&doc, 2, variant)
                .into_iter()
                .find(|id| matches!(doc.find_shape(2, *id).unwrap().geom, Geom::Text(_)))
                .unwrap();
            doc.find_shape_mut(2, target).unwrap().layout.breakpoints = vec![LayoutBreakpoint {
                max_width: 600.,
                text_size: Some(px),
                ..Default::default()
            }];
        }
        let property = crate::layout_components::expose_property(
            &mut doc,
            2,
            mid,
            label_id,
            "Label",
            crate::layout_components::PropertyKind::Text,
        )
        .unwrap();
        let instance = crate::layout_components::insert_instance(
            &mut doc,
            mid,
            0,
            Pt::new(120., 100.),
            Some(a),
        )
        .unwrap();
        doc.find_shape_mut(0, instance).unwrap().layout.interactions = vec![
            Interaction {
                transition: Transition::SlideRight,
                duration_ms: 900,
                ..interaction(Action::SetVariant { component: v1 })
            },
            Interaction {
                trigger: Trigger::Hover,
                transition: Transition::Dissolve,
                duration_ms: 700,
                ..interaction(Action::SetVariant { component: v2 })
            },
        ];
        let other = crate::layout_components::insert_instance(
            &mut doc,
            mid,
            0,
            Pt::new(330., 100.),
            Some(a),
        )
        .unwrap();
        crate::layout_components::set_property(
            &mut doc,
            0,
            instance,
            property,
            crate::layout_components::PropertyValue::Text("Local café Ω".into()),
        )
        .unwrap();
        let label_instance =
            crate::layout_components::property_object(&doc, 0, instance, property).unwrap();
        let reopened = crate::project::decode(&crate::project::encode(&doc).unwrap()).unwrap();
        let mut state = crate::layout_prototype::PrototypeState::default();
        state.start(&reopened, a).unwrap();
        state.activate(&reopened, instance, Trigger::Click).unwrap();
        assert_eq!(state.active_variants.get(&instance), Some(&v1));
        for name in ["Go B", "Back A"] {
            let source = reopened
                .layers
                .iter()
                .filter_map(|l| l.kind.shapes())
                .flatten()
                .find(|s| s.name == name)
                .unwrap()
                .id;
            state.activate(&reopened, source, Trigger::Click).unwrap();
        }
        assert_eq!(state.active_variants.get(&instance), Some(&v1));
        state.activate(&reopened, instance, Trigger::Hover).unwrap();
        assert_eq!(state.active_variants.get(&instance), Some(&v2));
        state.clear_hover();
        assert_eq!(state.active_variants.get(&instance), Some(&v1));
        assert!(!state.activate(&reopened, instance, Trigger::Click).unwrap());
        let preview = state.preview_document(&reopened).unwrap();
        let Geom::Text(label) = &preview.find_shape(0, label_instance).unwrap().geom else {
            panic!()
        };
        assert_eq!(label.content, "Local café Ω");
        assert_eq!(label.px, 18.);
        let html = export_html(&reopened, 0, a).unwrap();
        assert_eq!(html, export_html(&reopened, 0, a).unwrap());
        assert!(html.contains(&format!(
            "[data-state=\"variant-screen-{a}-{instance}-{v1}\"][data-node=\"{instance}\"]"
        )));
        assert!(!html.contains(&format!("{{[data-node=\"{instance}\"]")));
        assert!(!html.contains(&format!("id=\"screen-{v1}\"")));
        let mut compound = reopened.layout_snapshot();
        let actions = &mut compound
            .find_shape_mut(0, instance)
            .unwrap()
            .layout
            .interactions;
        let mut first = actions[0].clone();
        first.action = Action::SetVariant { component: v2 };
        actions.insert(0, first);
        let mut ordered = crate::layout_prototype::PrototypeState::default();
        ordered.start(&compound, a).unwrap();
        ordered
            .activate(&compound, instance, Trigger::Click)
            .unwrap();
        assert_eq!(ordered.active_variants.get(&instance), Some(&v1));
        if let Ok(directory) = std::env::var("OMADESIGN_LAYOUT_PROOF") {
            let path = std::path::Path::new(&directory);
            assert!(path.is_absolute() && directory.starts_with("/home/"));
            std::fs::create_dir_all(path).unwrap();
            std::fs::write(path.join("prototype.html"), &html).unwrap();
            std::fs::write(
                path.join("compound.html"),
                export_html(&compound, 0, a).unwrap(),
            )
            .unwrap();
            std::fs::write(
                path.join("prototype.oma"),
                crate::project::encode(&reopened).unwrap(),
            )
            .unwrap();
            std::fs::write(
                path.join("ids.json"),
                serde_json::json!({"a":a,"instance":instance,"other":other,"label":label_instance,"compact":v1,"wide":v2}).to_string(),
            )
            .unwrap();
            let mut expectations = Vec::new();
            for width in [390., 599., 600., 601., 768., 1440.] {
                for (name, trigger) in [
                    ("base", None),
                    ("compact", Some(Trigger::Click)),
                    ("wide", Some(Trigger::Hover)),
                ] {
                    let mut state = crate::layout_prototype::PrototypeState::default();
                    state.start(&reopened, a).unwrap();
                    if let Some(trigger) = trigger {
                        state.activate(&reopened, instance, trigger).unwrap();
                    }
                    let (preview, _) =
                        crate::ui::layout_presentation(&reopened, &state, width).unwrap();
                    let mut shapes = Vec::new();
                    for id in [instance, other, label_instance] {
                        let shape = preview.find_shape(0, id).unwrap();
                        let b = shape.geom.bbox();
                        let resolved = crate::layout::resolve_for_width(&shape.layout, width);
                        shapes.push(serde_json::json!({"id":id,"x":b.min.x,"y":b.min.y,"width":b.width(),"height":b.height(),"baseline":if let Geom::Text(run)=&shape.geom{Some(crate::text::caret_pt(run,0).y)}else{None},"px":if let Geom::Text(run)=&shape.geom{Some(run.px)}else{None},"gap":resolved.stack.as_ref().map(|s|s.gap),"direction":resolved.stack.as_ref().map(|s|s.direction)}));
                    }
                    expectations
                        .push(serde_json::json!({"width":width,"state":name,"shapes":shapes}));
                }
            }
            std::fs::write(
                path.join("variant-expected.json"),
                serde_json::to_string(&expectations).unwrap(),
            )
            .unwrap();
        }
    }
}

mod project_integration {
    use crate::geom::Pt;
    use crate::project::{decode, encode};

    #[test]
    fn layout_frames_round_trip_with_comments() {
        let mut doc = crate::layout_templates::build("layout-mobile", 390.0, 844.0, 72.0).unwrap();
        doc.comments.push(crate::cloud::CommentPin::new(
            Pt::new(40.0, 60.0),
            "Ada",
            "Tighten the stack",
            doc.layers[0]
                .kind
                .shapes()
                .unwrap()
                .iter()
                .find(|s| s.layout.frame)
                .map(|s| s.id),
        ));
        doc.cloud = Some(crate::cloud::CloudLink {
            project_id: "proj-1".into(),
            document_id: "doc-1".into(),
            enabled: true,
            collaborators: vec!["ada@example.com".into()],
            published: false,
            gallery_id: String::new(),
        });
        let encoded = encode(&doc).unwrap();
        // The template contains wrapped paragraphs. Version 8 preserves the new
        // Unicode wrapping defaults instead of applying the legacy migration.
        assert!(encoded.contains("\"version\":8"));
        let back = decode(&encoded).unwrap();
        let frames: Vec<_> = back.layers[0]
            .kind
            .shapes()
            .unwrap()
            .iter()
            .filter(|s| s.layout.frame)
            .collect();
        assert!(!frames.is_empty());
        assert!(
            back.layers[0]
                .kind
                .shapes()
                .unwrap()
                .iter()
                .any(|s| s.layout.parent.is_some())
        );
        assert_eq!(back.comments.len(), 1);
        assert!(!back.comments[0].resolved);
        assert_eq!(back.cloud.as_ref().unwrap().project_id, "proj-1");
        assert!(!back.cloud.as_ref().unwrap().published);
    }
}

mod screen_export_preset_integration {
    use crate::document::Document;
    use crate::ml::{NoProgress, Progress};
    use crate::screen_export::*;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn fixture() -> Document {
        let mut studio = crate::app::screen_export::tests::fixture();
        let target = studio.capture_export_assets().unwrap();
        studio.collect_export_assets(&target, true).unwrap();
        studio.doc
    }
    fn folder() -> std::path::PathBuf {
        let p =
            crate::test_support::scratch(&format!("export-presets-{}", crate::document::next_id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    fn plan(doc: &Document) -> Plan {
        Plan::new(doc, &[Scope::Asset(doc.screen_export.assets[0].id)]).unwrap()
    }

    #[test]
    fn craft_export_presets_mobile_and_density_write_exact_sizes_and_shared_settings() {
        let mut doc = fixture();
        doc.screen_export.prefix = "ui-".into();
        for (preset, expected) in [
            (
                Preset::Mobile,
                vec![("", 1., ""), ("", 2., "@2x"), ("", 3., "@3x")],
            ),
            (
                Preset::Density,
                vec![
                    ("ldpi", 0.75, ""),
                    ("mdpi", 1., ""),
                    ("hdpi", 1.5, ""),
                    ("xhdpi", 2., ""),
                    ("xxhdpi", 3., ""),
                    ("xxxhdpi", 4., ""),
                ],
            ),
        ] {
            let prior = doc.screen_export.clone();
            doc.screen_export = preset.catalog(&doc.screen_export);
            assert_eq!(doc.screen_export.prefix, prior.prefix);
            assert_eq!(doc.screen_export.assets, prior.assets);
            assert_eq!(doc.screen_export.rows.len(), expected.len());
            let ids: HashSet<_> = doc.screen_export.rows.iter().map(|row| row.id).collect();
            assert_eq!(ids.len(), expected.len());
            let root = folder();
            let before = crate::project::encode(&doc).unwrap();
            let outputs = plan(&doc).save(&root, &NoProgress).unwrap();
            assert_eq!(outputs.len(), expected.len());
            for (row, (folder, scale, suffix)) in doc.screen_export.rows.iter().zip(expected) {
                assert_eq!(
                    (row.folder.as_str(), row.resolution(), row.suffix.as_str()),
                    (folder, Resolution::Scale(scale), suffix)
                );
                let file = root.join(folder).join(format!("ui-Badge{suffix}.png"));
                let image = image::open(&file).unwrap().to_rgba8();
                let dimensions = ((16. * scale).round() as u32, (12. * scale).round() as u32);
                assert_eq!(image.dimensions(), dimensions);
                assert_eq!(
                    image.get_pixel(dimensions.0 / 2, dimensions.1 / 2).0,
                    [240, 30, 20, 255]
                );
                if let Some(retained) = std::env::var_os("OMADESIGN_EXPORT_PRESETS_QA") {
                    let destination = Path::new(&retained)
                        .join(if folder.is_empty() {
                            "mobile"
                        } else {
                            "density"
                        })
                        .join(folder);
                    std::fs::create_dir_all(&destination).unwrap();
                    std::fs::copy(&file, destination.join(file.file_name().unwrap())).unwrap();
                }
            }
            assert_eq!(crate::project::encode(&doc).unwrap(), before);
            assert_eq!(
                std::fs::read_dir(&root).unwrap().count(),
                if doc.screen_export.subfolders { 6 } else { 3 }
            );
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn craft_export_presets_native31_gate_keeps_old_rows_and_all_retained_folder_paths() {
        let mut doc = fixture();
        let old = crate::project::encode(&doc).unwrap();
        assert!(!old.contains("export_folder"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&old).unwrap()["version"],
            29
        );
        doc.screen_export = Preset::Density.catalog(&doc.screen_export);
        let mut parent = Document::new("Embedded", 30., 20., 96.);
        parent
            .motion
            .compositions
            .push(crate::motion::compositions::Composition::new(doc.clone()));
        for source in [&doc, &parent] {
            let encoded = crate::project::encode(source).unwrap();
            assert_eq!(
                crate::project::encode(&crate::project::decode(&encoded).unwrap()).unwrap(),
                encoded
            );
            let mut wire: serde_json::Value = serde_json::from_str(&encoded).unwrap();
            assert_eq!(wire["version"], 31);
            wire["version"] = 30.into();
            assert!(
                crate::project::decode(&wire.to_string())
                    .unwrap_err()
                    .contains("requires version 31")
            );
        }
        for path in [
            "/screen_export/export_subfolders",
            "/screen_export/rows/1/export_folder",
            "/@compositions/42/document/screen_export/rows/1/export_folder",
        ] {
            for value in [
                serde_json::json!(null),
                serde_json::json!({"Value":null}),
                serde_json::json!({"Value":"mdpi"}),
            ] {
                let mut retained = Document::new("Retained folders", 8., 8., 96.);
                retained.collaboration=Some(serde_json::from_value(serde_json::json!({"session":"folders","actor":"a","base":{},"changes":[{"id":{"actor":"a","seq":1},"clock":1,"seen":{},"edit":{"type":"write","writes":[{"path":path,"value":value}]}},{"id":{"actor":"a","seq":2},"clock":2,"seen":{},"edit":{"type":"toggle","target":{"actor":"a","seq":1},"enabled":false}}]})).unwrap());
                let encoded = crate::project::encode(&retained).unwrap();
                let mut wire: serde_json::Value = serde_json::from_str(&encoded).unwrap();
                assert_eq!(wire["version"], 31);
                crate::project::decode(&encoded).unwrap();
                wire["version"] = 30.into();
                assert!(
                    crate::project::validate_retained_json(&wire.to_string())
                        .unwrap_err()
                        .contains("requires version 31")
                );
            }
        }
        for invalid in [
            "..",
            ".",
            "../outside",
            "/absolute",
            "a/b",
            "a\\b",
            "trailing.",
        ] {
            let mut catalog = doc.screen_export.clone();
            catalog.rows[0].folder = invalid.into();
            assert!(catalog.validate().is_err());
        }
    }

    #[test]
    fn craft_export_presets_cancel_after_publication_and_concurrent_collision_preserve_foreign_files()
     {
        let mut doc = fixture();
        doc.screen_export = Preset::Density.catalog(&doc.screen_export);
        let root = folder();
        struct Cancel(std::path::PathBuf);
        impl Progress for Cancel {
            fn report(&self, _: &str, _: usize, _: usize) {}
            fn cancelled(&self) -> bool {
                self.0.join("ldpi/Badge.png").exists()
            }
        }
        assert!(plan(&doc).save(&root, &Cancel(root.clone())).is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        struct Collision {
            root: std::path::PathBuf,
            renders: AtomicUsize,
        }
        impl Progress for Collision {
            fn report(&self, stage: &str, _: usize, _: usize) {
                if stage == "Rendering export" && self.renders.fetch_add(1, Ordering::Relaxed) == 1
                {
                    std::fs::write(self.root.join("mdpi/Badge.png"), b"independent").unwrap();
                }
            }
            fn cancelled(&self) -> bool {
                false
            }
        }
        assert!(
            plan(&doc)
                .save(
                    &root,
                    &Collision {
                        root: root.clone(),
                        renders: AtomicUsize::new(0)
                    }
                )
                .unwrap_err()
                .contains("Cannot publish")
        );
        assert_eq!(
            std::fs::read(root.join("mdpi/Badge.png")).unwrap(),
            b"independent"
        );
        assert!(!root.join("ldpi").exists());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn craft_export_presets_symlink_and_replaced_directories_never_receive_output_or_foreign_cleanup()
     {
        use std::os::unix::fs::symlink;
        let mut doc = fixture();
        doc.screen_export = Preset::Density.catalog(&doc.screen_export);
        let root = folder();
        let outside = folder();
        std::fs::write(outside.join("keep"), b"keep").unwrap();
        symlink(&outside, root.join("ldpi")).unwrap();
        assert!(
            plan(&doc)
                .save(&root, &NoProgress)
                .unwrap_err()
                .contains("real directory")
        );
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
        std::fs::remove_file(root.join("ldpi")).unwrap();
        struct Replace {
            root: std::path::PathBuf,
            renders: AtomicUsize,
        }
        impl Progress for Replace {
            fn report(&self, stage: &str, _: usize, _: usize) {
                if stage == "Rendering export" && self.renders.fetch_add(1, Ordering::Relaxed) == 0
                {
                    std::fs::rename(self.root.join("ldpi"), self.root.join("moved")).unwrap();
                    std::fs::create_dir(self.root.join("ldpi")).unwrap();
                    std::fs::write(self.root.join("ldpi/keep"), b"independent").unwrap();
                }
            }
            fn cancelled(&self) -> bool {
                false
            }
        }
        assert!(
            plan(&doc)
                .save(
                    &root,
                    &Replace {
                        root: root.clone(),
                        renders: AtomicUsize::new(0)
                    }
                )
                .unwrap_err()
                .contains("subfolder changed")
        );
        assert_eq!(
            std::fs::read(root.join("ldpi/keep")).unwrap(),
            b"independent"
        );
        assert!(!root.join("moved/Badge.png").exists());
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"keep");
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }
}

mod screen_export_integration {
    use crate::{
        app::Studio,
        document::Document,
        export::Format,
        ml::{NoProgress, Progress},
        screen_export::*,
    };
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn folder() -> PathBuf {
        let p =
            crate::test_support::scratch(&format!("screen-export-{}", crate::document::next_id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn craft_export_sizing_feature30_current_embedded_retained_and_withdrawn_metadata() {
        let mut studio = fixture();
        let old = crate::project::encode(&studio.doc).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&old).unwrap()["version"],
            29
        );
        assert!(!old.contains("export_resolution"));
        studio.doc.screen_export.rows[0].set_resolution(Resolution::Width(512.));
        for nested in [false, true] {
            let doc = if nested {
                let mut parent = Document::new("Parent", 80., 60., 96.);
                parent
                    .motion
                    .compositions
                    .push(crate::motion::compositions::Composition::new(
                        studio.doc.clone(),
                    ));
                parent
            } else {
                studio.doc.clone()
            };
            let encoded = crate::project::encode(&doc).unwrap();
            let restored = crate::project::decode(&encoded).unwrap();
            assert_eq!(crate::project::encode(&restored).unwrap(), encoded);
            let mut wire: serde_json::Value = serde_json::from_str(&encoded).unwrap();
            assert_eq!(wire["version"], 30);
            wire["version"] = 29.into();
            assert!(
                crate::project::decode(&wire.to_string())
                    .unwrap_err()
                    .contains("requires version 30")
            );
        }
        for path in [
            "/screen_export/rows/0/export_resolution",
            "/@compositions/42/document/screen_export/rows/8/export_resolution/Width",
        ] {
            for value in [
                serde_json::json!({"Value":null}),
                serde_json::json!("List"),
                serde_json::json!({"Variant":"Width"}),
                serde_json::json!({"Value":{"Width":512}}),
            ] {
                for base in [false, true] {
                    let mut replica =
                        serde_json::json!({"session":"sizes","actor":"a","base":{},"changes":[]});
                    if base {
                        replica["base"][path] = value.clone();
                    } else {
                        replica["changes"] = serde_json::json!([
                            {"id":{"actor":"a","seq":1},"clock":1,"seen":{},"edit":{"type":"write","writes":[{"path":path,"value":value}]}},
                            {"id":{"actor":"a","seq":2},"clock":2,"seen":{},"edit":{"type":"toggle","target":{"actor":"a","seq":1},"enabled":false}}
                        ]);
                    }
                    let mut doc = Document::new("Retained", 10., 10., 96.);
                    doc.collaboration = Some(serde_json::from_value(replica).unwrap());
                    assert!(
                        doc.collaboration
                            .as_ref()
                            .unwrap()
                            .protocol_requirement()
                            .is_err()
                    );
                    let mut wire: serde_json::Value =
                        serde_json::from_str(&crate::project::encode(&doc).unwrap()).unwrap();
                    assert_eq!(wire["version"], 30, "{path} {base}");
                    wire["version"] = 29.into();
                    assert!(
                        crate::project::validate_retained_json(&wire.to_string())
                            .unwrap_err()
                            .contains("requires version 30")
                    );
                }
            }
            let mut doc = Document::new("Deleted resolution", 10., 10., 96.);
            doc.collaboration=Some(serde_json::from_value(serde_json::json!({"session":"sizes","actor":"a","base":{},"changes":[
                {"id":{"actor":"a","seq":1},"clock":1,"seen":{},"edit":{"type":"write","writes":[{"path":path,"value":null}]}},
                {"id":{"actor":"a","seq":2},"clock":2,"seen":{},"edit":{"type":"toggle","target":{"actor":"a","seq":1},"enabled":false}}
            ]})).unwrap());
            assert_eq!(
                doc.collaboration
                    .as_ref()
                    .unwrap()
                    .protocol_requirement()
                    .unwrap(),
                1
            );
            let encoded = crate::project::encode(&doc).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&encoded).unwrap()["version"],
                30
            );
            crate::project::decode(&encoded).unwrap();
            let mut wire: serde_json::Value = serde_json::from_str(&encoded).unwrap();
            wire["version"] = 29.into();
            assert!(
                crate::project::validate_retained_json(&wire.to_string())
                    .unwrap_err()
                    .contains("requires version 30")
            );
        }
    }

    #[test]
    fn craft_export_sizing_batch_uses_actual_asset_width_height_and_fractional_sources() {
        let mut studio = fixture();
        studio.doc.screen_export.rows = (0..3)
            .map(|i| Row {
                id: i + 1,
                suffix: format!("-{i}"),
                export_resolution: Some(
                    [
                        Resolution::Scale(0.5),
                        Resolution::Width(24.),
                        Resolution::Height(24.),
                    ][i as usize],
                ),
                ..Default::default()
            })
            .collect();
        let before = crate::project::encode(&studio.doc).unwrap();
        let root = folder();
        let output = Plan::new(
            &studio.doc,
            &[Scope::Asset(studio.doc.screen_export.assets[0].id)],
        )
        .unwrap()
        .save(&root, &NoProgress)
        .unwrap();
        assert_eq!(output.len(), 3);
        for (i, size) in [(0, (8, 6)), (1, (24, 18)), (2, (32, 24))] {
            let image = image::open(root.join(format!("Badge-{i}.png")))
                .unwrap()
                .to_rgba8();
            assert_eq!(image.dimensions(), size);
            assert_eq!(
                image.get_pixel(size.0 / 2, size.1 / 2).0,
                [240, 30, 20, 255]
            );
        }
        assert_eq!(crate::project::encode(&studio.doc).unwrap(), before);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn fixture() -> Studio {
        let mut s = crate::app::screen_export::tests::fixture();
        let target = s.capture_export_assets().unwrap();
        s.collect_export_assets(&target, true).unwrap();
        s
    }

    #[test]
    fn craft_screen_export_writes_actual_png_scales_and_vector_artwork_without_extra_shapes() {
        let mut s = fixture();
        s.doc.screen_export.rows.extend([
            Row {
                id: 2,
                scale: 2,
                suffix: "@2x".into(),
                ..Default::default()
            },
            Row {
                id: 3,
                format: Format::Svg,
                ..Default::default()
            },
        ]);
        let encoded = crate::project::encode(&s.doc).unwrap();
        let root = folder();
        let outputs = Plan::new(&s.doc, &[Scope::Asset(s.doc.screen_export.assets[0].id)])
            .unwrap()
            .save(&root, &NoProgress)
            .unwrap();
        assert_eq!(outputs.len(), 3);
        for (file, size) in [("Badge.png", (16, 12)), ("Badge@2x.png", (32, 24))] {
            let image = image::open(root.join(file)).unwrap().to_rgba8();
            assert_eq!(image.dimensions(), size);
            assert_eq!(image.get_pixel(4, 4).0, [240, 30, 20, 255]);
        }
        let svg = std::fs::read_to_string(root.join("Badge.svg")).unwrap();
        let (doc, _) = crate::formats::svg::read(&svg, "Roundtrip").unwrap();
        assert_eq!((doc.width, doc.height), (16., 12.));
        let pm = crate::compositor::render_export(&doc, 1).unwrap();
        assert_eq!(pm.pixel(4, 4).unwrap().red(), 240);
        assert_eq!(crate::project::encode(&s.doc).unwrap(), encoded);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn craft_screen_export_collisions_cancel_and_refused_formats_publish_nothing() {
        let mut s = fixture();
        let id = s.doc.screen_export.assets[0].id;
        let root = folder();
        std::fs::write(root.join("Badge.png"), b"accepted").unwrap();
        assert!(
            Plan::new(&s.doc, &[Scope::Asset(id)])
                .unwrap()
                .save(&root, &NoProgress)
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(std::fs::read(root.join("Badge.png")).unwrap(), b"accepted");
        std::fs::remove_file(root.join("Badge.png")).unwrap();
        struct Cancel(AtomicUsize);
        impl Progress for Cancel {
            fn report(&self, _: &str, _: usize, _: usize) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
            fn cancelled(&self) -> bool {
                self.0.load(Ordering::Relaxed) > 2
            }
        }
        assert!(
            Plan::new(&s.doc, &[Scope::Asset(id)])
                .unwrap()
                .save(&root, &Cancel(AtomicUsize::new(0)))
                .is_err()
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        s.doc.screen_export.rows.push(Row {
            id: 2,
            ..Default::default()
        });
        assert!(
            Plan::new(&s.doc, &[Scope::Asset(id)])
                .err()
                .unwrap()
                .contains("duplicate")
        );
        s.doc.screen_export.rows[1].suffix = "-pdf".into();
        s.doc.screen_export.rows[1].format = Format::Pdf;
        s.doc.motion.scene3d = Some(Default::default());
        assert!(
            Plan::new(&s.doc, &[Scope::Document])
                .unwrap()
                .save(&root, &NoProgress)
                .is_err()
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn craft_screen_export_native_gate_checks_current_nested_retained_and_underdeclared_data() {
        let s = fixture();
        let encoded = crate::project::encode(&s.doc).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(value["version"], 29);
        value["version"] = 28.into();
        assert!(
            crate::project::decode(&value.to_string())
                .unwrap_err()
                .contains("requires version 29")
        );
        let mut parent = Document::new("Nested", 20., 20., 96.);
        parent
            .motion
            .compositions
            .push(crate::motion::compositions::Composition::new(s.doc.clone()));
        let encoded = crate::project::encode(&parent).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&encoded).unwrap()["version"],
            29
        );
        assert_eq!(
            crate::project::decode(&encoded)
                .unwrap()
                .motion
                .compositions[0]
                .document
                .screen_export,
            s.doc.screen_export
        );
        let mut neutral = Document::new("Legacy", 20., 20., 96.);
        let text = crate::project::encode(&neutral).unwrap();
        assert!(!text.contains("screen_export"));
        neutral.collaboration=Some(serde_json::from_value(serde_json::json!({"session":"gate","actor":"a","base":{"/screen_export":{"Value":s.doc.screen_export}},"changes":[]})).unwrap());
        assert!(
            neutral
                .collaboration
                .as_ref()
                .unwrap()
                .protocol_requirement()
                .is_err()
        );
        let retained=serde_json::json!({"version":28,"doc":{"collaboration":{"changes":[{"edit":{"writes":[{"path":"/screen_export","value":{"Value":{"assets":[]}}}]}}]}}}).to_string();
        assert!(
            crate::project::validate_retained_json(&retained)
                .unwrap_err()
                .contains("requires version 29")
        );
    }

    #[test]
    fn craft_screen_export_concurrent_collision_rolls_back_only_own_publication() {
        let mut s = fixture();
        s.doc.screen_export.rows.push(Row {
            id: 2,
            scale: 2,
            suffix: "@2x".into(),
            ..Default::default()
        });
        let root = folder();
        struct Collision {
            root: PathBuf,
            renders: AtomicUsize,
        }
        impl Progress for Collision {
            fn report(&self, stage: &str, _: usize, _: usize) {
                if stage == "Rendering export" && self.renders.fetch_add(1, Ordering::Relaxed) == 1
                {
                    std::fs::write(self.root.join("Badge@2x.png"), b"independent writer").unwrap();
                }
            }
            fn cancelled(&self) -> bool {
                false
            }
        }
        let plan = Plan::new(&s.doc, &[Scope::Asset(s.doc.screen_export.assets[0].id)]).unwrap();
        assert!(
            plan.save(
                &root,
                &Collision {
                    root: root.clone(),
                    renders: AtomicUsize::new(0)
                }
            )
            .unwrap_err()
            .contains("Cannot publish")
        );
        assert!(!root.join("Badge.png").exists());
        assert_eq!(
            std::fs::read(root.join("Badge@2x.png")).unwrap(),
            b"independent writer"
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn craft_screen_export_keeps_actual_inside_center_outside_strokes_and_blur_tails() {
        use crate::{
            color::Rgba,
            document::{Stroke, StrokeAlignment},
            filter::{FilterStack, Fx},
        };
        for (alignment, dimensions) in [
            (StrokeAlignment::Inside, (16, 12)),
            (StrokeAlignment::Center, (20, 16)),
            (StrokeAlignment::Outside, (24, 20)),
        ] {
            let mut s = fixture();
            let (layer, id) = s.selection[0];
            s.doc.find_shape_mut(layer, id).unwrap().style.stroke = Some(Stroke {
                alignment,
                width: 4.,
                color: Rgba::BLACK,
                ..Default::default()
            });
            let before = crate::project::encode(&s.doc).unwrap();
            let root = folder();
            Plan::new(&s.doc, &[Scope::Asset(s.doc.screen_export.assets[0].id)])
                .unwrap()
                .save(&root, &NoProgress)
                .unwrap();
            let image = image::open(root.join("Badge.png")).unwrap().to_rgba8();
            assert_eq!(image.dimensions(), dimensions, "{alignment:?}");
            assert_eq!(
                image.get_pixel(0, dimensions.1 / 2).0,
                [0, 0, 0, 255],
                "{alignment:?}"
            );
            assert_eq!(
                image.get_pixel(dimensions.0 / 2, dimensions.1 / 2).0,
                [240, 30, 20, 255]
            );
            assert_eq!(crate::project::encode(&s.doc).unwrap(), before);
            std::fs::remove_dir_all(root).unwrap();
        }
        let mut s = fixture();
        let (layer, id) = s.selection[0];
        s.doc.find_shape_mut(layer, id).unwrap().filters = FilterStack {
            enabled: true,
            items: vec![Fx::Blur { std: 1. }],
            ..Default::default()
        };
        let root = folder();
        Plan::new(&s.doc, &[Scope::Asset(s.doc.screen_export.assets[0].id)])
            .unwrap()
            .save(&root, &NoProgress)
            .unwrap();
        let image = image::open(root.join("Badge.png")).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (40, 36));
        assert!(image.get_pixel(11, 18)[3] > 0);
        assert_eq!(image.get_pixel(0, 18)[3], 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn craft_screen_export_cubic_crop_uses_actual_extrema_not_sampled_points() {
        use crate::geom::{Anchor, Geom, Pt};
        let mut s = fixture();
        let (layer, id) = s.selection[0];
        let mut start = Anchor::corner(Pt::new(10., 10.));
        start.h_out = Pt::new(0., 1000.);
        let end = Anchor::corner(Pt::new(50., 10.));
        s.doc.find_shape_mut(layer, id).unwrap().geom = Geom::Path {
            anchors: vec![start, end],
            closed: true,
        };
        let asset = &s.doc.screen_export.assets[0];
        let doc = asset.document(&s.doc).unwrap();
        assert_eq!(doc.width, 40.);
        assert!((doc.height - 4000. / 9.).abs() < 0.001);
        s.doc.screen_export.rows[0].scale = 8;
        let root = folder();
        Plan::new(&s.doc, &[Scope::Asset(asset.id)])
            .unwrap()
            .save(&root, &NoProgress)
            .unwrap();
        let image = image::open(root.join("Badge.png")).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (320, 3556));
        assert!(image.rows().skip(3553).flatten().any(|pixel| pixel[3] > 0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn craft_export_options_bleed_quality_and_variants_publish_actual_files() {
        let mut s = fixture();
        let id = s.doc.screen_export.assets[0].id;
        s.doc.screen_export.rows = vec![
            Row {
                id: 1,
                suffix: "-bleed".into(),
                bleed: 2.,
                ..Default::default()
            },
            Row {
                id: 2,
                format: Format::Jpeg,
                suffix: "-q".into(),
                quality: Some(40),
                ..Default::default()
            },
            Row {
                id: 3,
                suffix: "-8".into(),
                variant: Some(transcode::Variant::Png8),
                ..Default::default()
            },
            Row {
                id: 4,
                suffix: "-w".into(),
                variant: Some(transcode::Variant::WebP),
                ..Default::default()
            },
            Row {
                id: 5,
                suffix: "-g".into(),
                variant: Some(transcode::Variant::Gif),
                ..Default::default()
            },
        ];
        let root = folder();
        let outputs = Plan::new(&s.doc, &[Scope::Asset(id)])
            .unwrap()
            .save(&root, &NoProgress)
            .unwrap();
        assert_eq!(outputs.len(), 5);
        let bled = image::open(root.join("Badge-bleed.png"))
            .unwrap()
            .to_rgba8();
        assert_eq!(
            bled.dimensions(),
            (20, 16),
            "2 units of bleed on every side"
        );
        assert_eq!(
            bled.get_pixel(6, 6).0,
            [240, 30, 20, 255],
            "artwork stays in place inside the bleed"
        );
        let q40 = std::fs::read(root.join("Badge-q.jpg")).unwrap();
        assert_eq!(image::guess_format(&q40).unwrap(), image::ImageFormat::Jpeg);
        let p8 = std::fs::read(root.join("Badge-8.png")).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(&p8))
            .read_info()
            .unwrap();
        assert_eq!(decoder.info().color_type, png::ColorType::Indexed);
        assert_eq!(
            image::load_from_memory(&p8)
                .unwrap()
                .to_rgba8()
                .get_pixel(4, 4)
                .0,
            [240, 30, 20, 255]
        );
        let webp = image::open(root.join("Badge-w.webp")).unwrap().to_rgba8();
        assert_eq!(webp.get_pixel(4, 4).0, [240, 30, 20, 255], "lossless WebP");
        assert_eq!(
            image::guess_format(&std::fs::read(root.join("Badge-g.gif")).unwrap()).unwrap(),
            image::ImageFormat::Gif
        );
        let names: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains("render")),
            "no staging leftovers: {names:?}"
        );
        assert_eq!(names.len(), 5);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn craft_export_options_feature38_only_with_options_and_invalid_rows_refused() {
        let mut s = fixture();
        let base: serde_json::Value =
            serde_json::from_str(&crate::project::encode(&s.doc).unwrap()).unwrap();
        assert_eq!(base["version"], 29);
        s.doc.screen_export.rows[0].variant = Some(transcode::Variant::WebP);
        let encoded = crate::project::encode(&s.doc).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(value["version"], 38);
        assert!(encoded.contains("export_variant"));
        assert_eq!(
            crate::project::encode(&crate::project::decode(&encoded).unwrap()).unwrap(),
            encoded
        );
        value["version"] = 37.into();
        assert!(crate::project::decode(&value.to_string()).is_err());
        for bad in [
            Row {
                id: 9,
                bleed: -1.,
                ..Default::default()
            },
            Row {
                id: 9,
                bleed: f32::NAN,
                ..Default::default()
            },
            Row {
                id: 9,
                quality: Some(50),
                ..Default::default()
            },
            Row {
                id: 9,
                format: Format::Jpeg,
                quality: Some(0),
                ..Default::default()
            },
            Row {
                id: 9,
                format: Format::Jpeg,
                variant: Some(transcode::Variant::Gif),
                ..Default::default()
            },
        ] {
            let mut catalog = s.doc.screen_export.clone();
            catalog.rows = vec![bad.clone()];
            assert!(catalog.validate().is_err(), "{bad:?}");
        }
    }
}

mod selection_coverage_integration {
    use crate::{app::masking::SelectionSpace, selection_coverage::*};

    #[test]
    fn craft_selection_precision_morphology_and_combine_never_quantize_to_bytes() {
        let a = f32::from_bits(0x3e800001);
        let values = [a, 0.5, 0.75];
        let space = SelectionSpace {
            w: 3,
            h: 1,
            transform: tiny_skia::Transform::identity(),
        };
        let grow = crate::app::pixel_selection::edit_admitted(
            &values,
            space,
            crate::app::pixel_selection::Edit::Grow { radius: 1 },
        )
        .unwrap()
        .unwrap()
        .0;
        assert_eq!(grow.as_slice(), &[0.5, 0.75, 0.75]);
        let feather = crate::app::pixel_selection::edit_admitted(
            &values,
            space,
            crate::app::pixel_selection::Edit::Feather { radius: 1 },
        )
        .unwrap()
        .unwrap()
        .0;
        for (i, v) in feather.iter().enumerate() {
            let expected = values[i.saturating_sub(1)..(i + 2).min(3)]
                .iter()
                .map(|v| f64::from(*v))
                .sum::<f64>()
                / 9.;
            assert!((f64::from(*v) - expected).abs() < 2e-8);
        }
        let subtract = combine(
            Some(&values),
            &[a / 2., 0.1, 0.],
            crate::paint::PixelCombine::Subtract,
        )
        .unwrap();
        assert_eq!(subtract[0].to_bits(), (a - a / 2.).to_bits());
        assert_eq!(subtract[2].to_bits(), values[2].to_bits());
        let bytes = mask_pixels(&[0., 64. / 255., 128. / 255., 1.], 4, 1).unwrap();
        assert!(bytes.native.is_none());
        assert_eq!(
            bytes.data.as_slice(),
            &[
                0, 0, 0, 255, 64, 64, 64, 255, 128, 128, 128, 255, 255, 255, 255, 255
            ]
        );
        let pixels = mask_pixels(&values, 3, 1).unwrap();
        assert!(pixels.native.is_some());
        for (i, v) in values.iter().enumerate() {
            assert_eq!(pixels.sample(i)[0].to_bits(), v.to_bits());
        }
    }
}

mod source_attachment_integration {
    use crate::source_attachment::*;

    #[test]
    fn source_attachment_placement_keeps_references_through_undo_redo_and_reopen() {
        use crate::{
            document::{Document, Layer, Shape, Style},
            geom::Pt,
        };
        let mut source = Document::new("placed", 12., 12., 72.);
        source.layers = vec![Layer::vector("art")];
        source.layers[0].kind.shapes_mut().unwrap().push(Shape::new(
            crate::geom::Geom::Rect {
                origin: Pt::ZERO,
                size: Pt::splat(12.),
                radius: 0.,
            },
            Style::default(),
        ));
        let attachment =
            SourceAttachment::new("original.ai", "illustrator", vec![42, 0, 255]).unwrap();
        let id = source.retain_source(attachment.clone());
        source.layers[0].source_attachment = Some(id.clone());
        let mut studio = crate::app::Studio::default();
        studio
            .place_brand_imported(crate::import::Imported::Document(source), Pt::splat(100.))
            .unwrap();
        assert_eq!(studio.doc.source(&id).unwrap(), &attachment);
        assert!(
            studio
                .doc
                .layers
                .iter()
                .any(|l| l.source_attachment.as_deref() == Some(&id))
        );
        studio.undo();
        assert!(studio.doc.sources.is_empty());
        studio.redo();
        let reopened =
            crate::project::decode(&crate::project::encode(&studio.doc).unwrap()).unwrap();
        assert_eq!(reopened.source(&id).unwrap().bytes(), &[42, 0, 255]);
    }
}

mod text_metrics_integration {
    use crate::{
        app::Studio,
        geom::{Geom, Leading, Pt, TypeRun},
        text::*,
    };

    fn run(content: &str) -> TypeRun {
        TypeRun {
            content: content.into(),
            font: crate::test_support::ebgaramond_font().into(),
            px: 40.,
            ..Default::default()
        }
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.02, "{a} != {b}");
    }

    use eframe::egui::{self, Event, Key, Modifiers};

    fn key(studio: &mut Studio, key: Key, modifiers: Modifiers) {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ui| studio.handle_shortcuts(ui.ctx()),
        );
        output.textures_delta.clear();
    }

    #[test]
    fn keyboard_increments_reset_defaults_history_and_roundtrip() {
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.active_layer = Some(1);
        studio.text_font = run("").font;
        studio.patch_character(|s| s.vscale = Some(125.));
        studio.place_text(Pt::ZERO);
        studio.type_insert("AV typography");
        assert_eq!(
            studio.selected_type().unwrap().character_style(0).vscale,
            Some(125.)
        );
        studio.startup_preferences.tracking_step = 30;
        studio.startup_preferences.leading_step = 3;
        studio.startup_preferences.baseline_step = 4;
        {
            let e = studio.type_edit.as_mut().unwrap();
            e.anchor = 0;
            e.caret = 2;
        }
        let alt = Modifiers {
            alt: true,
            ..Modifiers::NONE
        };
        key(&mut studio, Key::ArrowRight, alt);
        near(
            studio
                .selected_type()
                .unwrap()
                .character_style(0)
                .tracking
                .unwrap(),
            30.,
        );
        key(
            &mut studio,
            Key::ArrowRight,
            Modifiers {
                ctrl: true,
                command: true,
                ..alt
            },
        );
        near(
            studio
                .selected_type()
                .unwrap()
                .character_style(0)
                .tracking
                .unwrap(),
            180.,
        );
        key(&mut studio, Key::ArrowDown, alt);
        let expected = studio.selected_type().unwrap().line_height() + 3.;
        assert_eq!(
            studio.selected_type().unwrap().character_style(0).leading,
            Some(Leading::Fixed(expected))
        );
        key(&mut studio, Key::ArrowUp, Modifiers { shift: true, ..alt });
        near(
            studio
                .selected_type()
                .unwrap()
                .character_style(0)
                .baseline_shift
                .unwrap(),
            4.,
        );
        {
            let e = studio.type_edit.as_mut().unwrap();
            e.anchor = 1;
            e.caret = 1;
        }
        key(&mut studio, Key::ArrowLeft, alt);
        assert_eq!(
            studio.selected_type().unwrap().manual_kern.get(&1),
            Some(&-30.)
        );
        {
            let e = studio.type_edit.as_mut().unwrap();
            e.anchor = 0;
            e.caret = 2;
        }
        key(
            &mut studio,
            Key::Q,
            Modifiers {
                ctrl: true,
                command: true,
                ..alt
            },
        );
        let r = studio.selected_type().unwrap();
        assert!(r.manual_kern.is_empty());
        assert_eq!(r.character_style(0).tracking, Some(0.));
        studio.commit_type_edit();
        studio.undo();
        studio.redo();
        assert_eq!(studio.selected_type().unwrap().spans, r.spans);
        let encoded = crate::project::encode(&studio.doc).unwrap();
        assert!(encoded.contains("\"version\":12"));
        let restored = crate::project::decode(&encoded).unwrap();
        let t = restored.layers[1]
            .kind
            .shapes()
            .unwrap()
            .iter()
            .find_map(|s| {
                if let Geom::Text(t) = &s.geom {
                    Some(t)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(t.spans, r.spans);
        let html = paragraph_html(t);
        assert!(html.contains("top:-4px"));
        assert!(
            html.contains("letter-spacing:calc(0em + var(--oma-paragraph-letter-spacing, 0em))")
        );
    }

    #[test]
    fn clipboard_keeps_spacing_styles_and_internal_pair_positions() {
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.active_layer = Some(1);
        studio.text_font = run("").font;
        studio.place_text(Pt::ZERO);
        studio.type_insert("AV xx");
        {
            let e = studio.type_edit.as_mut().unwrap();
            e.anchor = 0;
            e.caret = 2;
        }
        studio.patch_character(|s| {
            s.tracking = Some(80.);
            s.baseline_shift = Some(5.);
        });
        studio.patch_type(|r| {
            r.manual_kern.insert(1, -50.);
        });
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Copy],
                ..Default::default()
            },
            |ui| studio.handle_shortcuts(ui.ctx()),
        );
        output.textures_delta.clear();
        {
            let e = studio.type_edit.as_mut().unwrap();
            e.anchor = 5;
            e.caret = 5;
        }
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Paste("AV".into())],
                ..Default::default()
            },
            |ui| studio.handle_shortcuts(ui.ctx()),
        );
        output.textures_delta.clear();
        let run = studio.selected_type().unwrap();
        assert_eq!(run.manual_kern.get(&6), Some(&-50.));
        assert_eq!(run.character_style(5).tracking, Some(80.));
        assert_eq!(run.character_style(6).baseline_shift, Some(5.));
        assert_eq!(run.character_style(3).tracking, None);
    }
}

mod text_opentype_integration {
    use crate::{app::Studio, geom::Pt, text::*};
    use eframe::egui::{self, Event};

    #[test]
    fn pending_features_clipboard_and_history_preserve_ranges() {
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.active_layer = Some(1);
        studio.text_font = crate::test_support::ebgaramond_font().into();
        studio.place_text(Pt::new(20., 60.));
        studio.type_insert("fi fi");
        {
            let edit = studio.type_edit.as_mut().unwrap();
            edit.anchor = 0;
            edit.caret = 2;
        }
        studio.patch_feature(*b"liga", 0);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Copy],
                ..Default::default()
            },
            |ui| studio.handle_shortcuts(ui.ctx()),
        );
        output.textures_delta.clear();
        {
            let edit = studio.type_edit.as_mut().unwrap();
            edit.anchor = 5;
            edit.caret = 5;
        }
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Paste("fi".into())],
                ..Default::default()
            },
            |ui| studio.handle_shortcuts(ui.ctx()),
        );
        output.textures_delta.clear();
        assert_eq!(
            feature_value(&studio.selected_type().unwrap(), 5, *b"liga"),
            0
        );
        studio.patch_feature(*b"smcp", 1);
        studio.type_insert("a");
        let run = studio.selected_type().unwrap();
        assert_eq!(feature_value(&run, 7, *b"smcp"), 1);
        assert_eq!(feature_value(&run, 6, *b"smcp"), 0);
        studio.commit_type_edit();
        studio.undo();
        studio.redo();
        assert_eq!(studio.selected_type().unwrap().spans, run.spans);
        let encoded = crate::project::encode(&studio.doc).unwrap();
        assert!(encoded.contains(&format!("\"version\":{}", crate::project::RICH_TEXT)));
        let decoded = crate::project::decode(&encoded).unwrap();
        let restored = decoded.layers[1]
            .kind
            .shapes()
            .unwrap()
            .iter()
            .find_map(|s| {
                if let crate::geom::Geom::Text(t) = &s.geom {
                    Some(t)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(restored.spans, run.spans);
    }

    #[test]
    fn exclusive_features_are_one_object_undo_action() {
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.active_layer = Some(1);
        studio.place_text(Pt::ZERO);
        studio.type_insert("123 ordinal");
        studio.commit_type_edit();
        let before = studio.selected_type().unwrap();
        let count = studio.history.len();
        studio.patch_features(&[(*b"onum", 1), (*b"lnum", 0), (*b"pnum", 0), (*b"tnum", 1)]);
        assert_eq!(studio.history.len(), count + 1);
        let after = studio.selected_type().unwrap();
        assert_eq!(feature_value(&after, 0, *b"onum"), 1);
        studio.undo();
        assert_eq!(studio.selected_type().unwrap(), before);
        studio.redo();
        assert_eq!(studio.selected_type().unwrap(), after);
        studio.patch_features(&[(*b"sups", 1), (*b"subs", 0), (*b"ordn", 0)]);
        studio.undo();
        assert_eq!(studio.selected_type().unwrap(), after);
    }
}

mod text_svg_fonts_integration {
    use crate::{
        color::Rgba,
        document::{Document, Fill, Layer, Shape, Style},
        geom::{Geom, Pt, TypeRun},
        text::variations::FontVariations,
    };

    fn font_path() -> &'static str {
        crate::test_support::ebgaramond_font()
    }

    fn sample() -> Document {
        let mut doc = Document::new("Portable SVG fonts", 520., 220., 72.);
        doc.transparent = true;
        doc.layers = vec![Layer::vector("Editable text")];
        for (i, weight) in [400., 800., 400.].into_iter().enumerate() {
            let mut run = TypeRun {
                font: font_path().into(),
                font_variations: FontVariations::new(vec![(*b"wght", weight)]).unwrap(),
                content: if i == 2 { "AVAV" } else { "Variable AV fi12" }.into(),
                px: 32.,
                origin: Pt::new(24., 50. + i as f32 * 64.),
                ..Default::default()
            };
            if i == 2 {
                run.set_character_style(0, 2, |s| {
                    s.font_variations = Some(FontVariations::new(vec![(*b"wght", 800.)]).unwrap())
                });
            }
            let mut shape = Shape::new(
                Geom::Text(run),
                Style {
                    fill: Fill::Solid(Rgba::BLACK),
                    stroke: None,
                },
            );
            crate::text::fill_contours(&mut shape.geom);
            doc.layers[0].kind.shapes_mut().unwrap().push(shape);
        }
        doc
    }

    fn error(a: &Document, b: &Document) -> f64 {
        let a = crate::compositor::render_export(a, 1).unwrap();
        let b = crate::compositor::render_export(b, 1).unwrap();
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        a.data()
            .iter()
            .zip(b.data())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum::<u64>() as f64
            / a.data().len() as f64
    }

    fn root() -> std::path::PathBuf {
        std::env::var_os("OMADESIGN_SVG_font_path()_QA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join(".artifacts/svg-font-tests")
            })
    }

    #[test]
    fn craft_svg_fonts_imported_native_typing_keeps_face_axes_one_undo_and_reopen() {
        let original = sample();
        let before_source = crate::project::encode(&original).unwrap();
        let svg = crate::svg::export_embedded(&original).unwrap();
        let (doc, notes) = crate::formats::svg::read(&svg, "Type imported font").unwrap();
        assert!(notes.is_empty());
        let mut studio = crate::app::Studio::new();
        studio.show_welcome = false;
        studio.doc = doc;
        let (layer, id, caret, old_length, font) = studio
            .doc
            .layers
            .iter()
            .enumerate()
            .flat_map(|(li, l)| l.kind.shapes().into_iter().flatten().map(move |s| (li, s)))
            .find_map(|(li, s)| {
                let Geom::Text(run) = &s.geom else {
                    return None;
                };
                let n = run.content.chars().count();
                (run.content == "Variable AV fi12"
                    && crate::text::variations::at(run, 0)
                        .settings()
                        .contains(&(*b"wght", 800.)))
                .then(|| (li, s.id, crate::text::caret_pt(run, n), n, run.font.clone()))
            })
            .unwrap();
        studio.selection = vec![(layer, id)];
        studio.active_layer = Some(layer);
        studio.mark();
        studio.history.clear();
        let before = crate::project::encode(&studio.doc).unwrap();
        studio.begin_type_edit((layer, id), caret);
        studio.type_insert(" QZ");
        studio.commit_type_edit();
        assert_eq!(studio.history.len(), 1);
        let Geom::Text(run) = &studio.doc.find_shape(layer, id).unwrap().geom else {
            panic!()
        };
        assert_eq!(run.content, "Variable AV fi12 QZ");
        assert_eq!(run.font, font);
        assert!(
            run.spans
                .iter()
                .filter(|s| s.end > old_length)
                .all(|s| s.font.is_none())
        );
        assert_eq!(
            run.character_style(old_length + 1).font.as_deref(),
            Some(font.as_str())
        );
        let resolved = crate::text::svg_type::layout(run).unwrap();
        assert!(
            resolved
                .styles
                .iter()
                .filter(|(at, _)| *at >= old_length)
                .all(|(_, style)| style.font.as_deref() == Some(font.as_str()))
        );
        assert!(
            crate::text::variations::at(run, old_length + 1)
                .settings()
                .contains(&(*b"wght", 800.))
        );
        let after = crate::project::encode(&studio.doc).unwrap();
        let reopened = crate::project::decode(&after).unwrap();
        assert_eq!(error(&studio.doc, &reopened), 0.);
        let edited = crate::svg::export_embedded(&studio.doc).unwrap();
        assert!(edited.contains(" QZ"));
        let (reimported, notes) = crate::formats::svg::read(&edited, "Edited SVG").unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert!(error(&studio.doc, &reimported) < 1.5);
        studio.undo();
        assert_eq!(crate::project::encode(&studio.doc).unwrap(), before);
        studio.redo();
        assert_eq!(crate::project::encode(&studio.doc).unwrap(), after);
        assert_eq!(crate::project::encode(&original).unwrap(), before_source);
        let out = root();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("edited.svg"), edited).unwrap();
        std::fs::write(out.join("edited.oma"), after).unwrap();
        std::fs::write(
            out.join("edited-native.png"),
            crate::compositor::export_png(&studio.doc, 1).unwrap(),
        )
        .unwrap();
    }

    fn doc() -> Document {
        let mut d = Document::new("SVG native text layouts", 760., 400., 72.);
        d.transparent = true;
        d.layers = vec![Layer::vector("Live text")];
        d
    }

    fn text(content: &str) -> TypeRun {
        TypeRun {
            font: font_path().into(),
            font_variations: FontVariations::new(vec![(*b"wght", 700.)]).unwrap(),
            content: content.into(),
            px: 30.,
            origin: Pt::new(25., 60.),
            ..Default::default()
        }
    }

    fn shape(run: TypeRun) -> Shape {
        let mut s = Shape::new(
            Geom::Text(run),
            Style {
                fill: Fill::Solid(Rgba::BLACK),
                stroke: None,
            },
        );
        crate::text::fill_contours(&mut s.geom);
        s
    }

    fn add(d: &mut Document, s: Shape) -> u64 {
        let id = s.id;
        d.layers[0].kind.shapes_mut().unwrap().push(s);
        id
    }

    #[test]
    fn craft_svg_text_layout_imported_feature_controls_change_real_glyphs_and_one_undo() {
        let mut source = doc();
        let mut run = text("office AVATAR 1234");
        run.smcp = true;
        add(&mut source, shape(run));
        let svg = crate::svg::export_embedded(&source).unwrap();
        let (imported, notes) = crate::formats::svg::read(&svg, "Feature editing").unwrap();
        assert!(notes.is_empty());
        let mut s = crate::app::Studio::new();
        s.show_welcome = false;
        s.doc = imported;
        let hit = s
            .doc
            .layers
            .iter()
            .enumerate()
            .find_map(|(li, l)| {
                l.kind
                    .shapes()
                    .into_iter()
                    .flatten()
                    .find(|n| matches!(n.geom, Geom::Text(_)))
                    .map(|n| (li, n.id))
            })
            .unwrap();
        s.selection = vec![hit];
        s.active_layer = Some(hit.0);
        s.mark();
        s.history.clear();
        let before = crate::project::encode(&s.doc).unwrap();
        let image = crate::compositor::export_png(&s.doc, 1).unwrap();
        s.patch_features(&[(*b"smcp", 0), (*b"c2sc", 0)]);
        assert_eq!(s.history.len(), 1);
        let Geom::Text(run) = &s.doc.find_shape(hit.0, hit.1).unwrap().geom else {
            panic!()
        };
        assert_eq!(crate::text::feature_value(run, 0, *b"smcp"), 0);
        assert_eq!(crate::text::feature_value(run, 0, *b"c2sc"), 0);
        let after = crate::project::encode(&s.doc).unwrap();
        let changed = crate::compositor::export_png(&s.doc, 1).unwrap();
        assert_ne!(image, changed);
        let reopened = crate::project::decode(&after).unwrap();
        assert_eq!(
            changed,
            crate::compositor::export_png(&reopened, 1).unwrap()
        );
        s.undo();
        assert_eq!(crate::project::encode(&s.doc).unwrap(), before);
        s.redo();
        assert_eq!(crate::project::encode(&s.doc).unwrap(), after);
    }
}

mod text_variations_integration {
    use crate::{
        geom::{Geom, Pt, TypeRun},
        text::variations::*,
    };

    fn font_path() -> &'static str {
        crate::test_support::ebgaramond_font()
    }

    fn point(weight: f32) -> FontVariations {
        FontVariations::new(vec![(*b"wght", weight)]).unwrap()
    }

    fn run() -> TypeRun {
        TypeRun {
            content: "AV fi Hgj".into(),
            font: font_path().into(),
            px: 42.,
            origin: Pt::new(20., 70.),
            ..Default::default()
        }
    }

    #[test]
    fn craft_variable_font_mixed_axis_spans_shape_in_one_story_and_plain_font_override_resets_axes()
    {
        let mut base = run();
        base.content = "fiAV".into();
        base.font_variations = point(400.);
        let default = crate::text::compose(&base);
        base.set_character_style(0, 2, |s| s.font_variations = Some(point(800.)));
        assert_eq!(at(&base, 0), point(800.));
        assert_eq!(at(&base, 2), point(400.));
        let varied = crate::text::compose(&base);
        assert_ne!(varied[0].width, default[0].width);
        assert_eq!(
            varied[0].glyphs.iter().filter(|g| g.cluster < 2).count(),
            1,
            "Style interval retains the real fi ligature"
        );
        let mut heavy = base.clone();
        heavy.content = "fi".into();
        heavy.spans.clear();
        heavy.font_variations = point(800.);
        assert_eq!(
            varied[0].glyphs[0].advance,
            crate::text::compose(&heavy)[0].glyphs[0].advance
        );
        base.set_character_style(0, 2, |s| {
            s.font = Some(font_path().into());
            s.font_variations = None;
        });
        assert!(at(&base, 0).is_empty());
        assert_eq!(at(&base, 2), point(400.));
        let mut destination = run();
        destination.content = "fi".into();
        destination.font_variations = point(800.);
        let copied = crate::clipboard::type_style::RichText::from_run(&base, 0, 2);
        copied.apply_styles(&mut destination, 0);
        assert!(at(&destination, 0).is_empty());
    }

    fn run_weighted(weight: f32) -> TypeRun {
        TypeRun {
            content: "AV fi Font".into(),
            font: font_path().into(),
            px: 36.,
            font_variations: FontVariations::new(vec![(*b"wght", weight)]).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn craft_variable_font_find_replace_preserves_unmatched_axis_ranges_and_one_document_undo() {
        let _pool_exclusive = crate::resources::test_exclusive();
        let mut s = crate::app::Studio::new();
        s.show_welcome = false;
        s.doc = crate::document::Document::new("Axis replacements", 300., 180., 96.);
        s.doc.layers = vec![crate::document::Layer::vector("Text")];
        let mut run = run_weighted(700.);
        run.set_character_style(0, 2, |span| {
            span.font_variations = Some(FontVariations::new(vec![(*b"wght", 800.)]).unwrap())
        });
        let mut shape =
            crate::document::Shape::new(Geom::Text(run), crate::document::Style::default());
        crate::text::fill_contours(&mut shape.geom);
        let id = shape.id;
        s.doc.layers[0].kind.shapes_mut().unwrap().push(shape);
        s.selection = vec![(0, id)];
        s.active_layer = Some(0);
        s.mark();
        s.history.clear();
        let before = crate::project::encode(&s.doc).unwrap();
        let rows = s.font_usage().unwrap();
        assert_eq!(rows.len(), 2);
        let row = rows.iter().find(|r| r.info.style.contains("800")).unwrap();
        let target = s
            .capture_font_change(crate::app::type_commands::TextScope::Document, &row.from)
            .unwrap();
        assert_eq!(s.replace_font_usage(&target, font_path()).unwrap(), 1);
        assert_eq!(s.history.len(), 1);
        let Geom::Text(run) = &s.doc.find_shape(0, id).unwrap().geom else {
            panic!()
        };
        assert!(at(run, 0).is_empty());
        assert_eq!(at(run, 2).settings(), &[(*b"wght", 700.)]);
        let after = crate::project::encode(&s.doc).unwrap();
        s.undo();
        assert_eq!(crate::project::encode(&s.doc).unwrap(), before);
        s.redo();
        assert_eq!(crate::project::encode(&s.doc).unwrap(), after);
    }
}

mod text_geometry_integration {
    use crate::{
        app::Studio,
        document::{Shape, Style},
        geom::{Geom, Pt},
        text_geometry::*,
    };
    use std::collections::HashMap;

    fn scene() -> (Studio, u64, u64) {
        let mut studio = Studio::new();
        let guide = Shape::new(
            Geom::Ellipse {
                center: Pt::new(300., 300.),
                radii: Pt::splat(120.),
            },
            Style::default(),
        );
        let guide_id = guide.id;
        studio.doc.layers[1].kind.shapes_mut().unwrap().push(guide);
        studio.active_layer = Some(1);
        studio.place_text_on_path(Pt::new(420., 300.), (1, guide_id));
        studio.type_insert("Curved ligatures ffi");
        studio.commit_type_edit();
        let id = studio.selection[0].1;
        (studio, guide_id, id)
    }

    #[test]
    fn linked_paths_reflow_on_transform_release_on_delete_and_restore_on_undo() {
        let (mut studio, guide, id) = scene();
        let before = studio.doc.find_shape(1, id).unwrap().geom.clone();
        studio
            .doc
            .find_shape_mut(1, guide)
            .unwrap()
            .geom
            .translate(Pt::new(50., 20.));
        studio.mark();
        let Geom::Text(after) = &studio.doc.find_shape(1, id).unwrap().geom else {
            panic!()
        };
        let Geom::Text(before) = before else { panic!() };
        assert!((after.contours[0][0] - before.contours[0][0] - Pt::new(50., 20.)).length() < 0.01);
        studio.selection = vec![(1, guide)];
        studio.delete_selection();
        let Geom::Text(run) = &studio.doc.find_shape(1, id).unwrap().geom else {
            panic!()
        };
        assert!(run.on_path.is_none());
        studio.undo();
        let Geom::Text(run) = &studio.doc.find_shape(1, id).unwrap().geom else {
            panic!()
        };
        assert_eq!(run.on_path.as_ref().unwrap().path_id, guide);
    }

    #[test]
    fn linked_save_load_copy_and_outlined_svg_preserve_positions() {
        let (studio, guide, id) = scene();
        let encoded = crate::project::encode(&studio.doc).unwrap();
        let restored = crate::project::decode(&encoded).unwrap();
        let original = studio.doc.find_shape(1, id).unwrap();
        let loaded = restored.find_shape(1, id).unwrap();
        let Geom::Text(a) = &original.geom else {
            panic!()
        };
        let Geom::Text(b) = &loaded.geom else {
            panic!()
        };
        assert_eq!(a.contours, b.contours);
        let svg = crate::svg::export(&restored).unwrap();
        assert!(svg.contains(&format!("<path id=\"oma-{id}\"")));
        let mut copy = original.clone();
        remap_copy(
            &mut copy,
            &HashMap::from([(id, id + 1000), (guide, guide + 1000)]),
        );
        let Geom::Text(c) = copy.geom else { panic!() };
        assert_eq!(c.on_path.unwrap().path_id, guide + 1000);
        let mut copy = original.clone();
        remap_copy(&mut copy, &HashMap::from([(id, id + 1000)]));
        let Geom::Text(c) = copy.geom else { panic!() };
        assert!(c.on_path.is_none());
    }
}

mod text_geometry_area_integration {
    use crate::{
        document::Shape,
        geom::{Bounds, Geom, Pt, TextFrame, TypeRun},
    };

    fn run() -> TypeRun {
        TypeRun{origin:Pt::new(20.,37.),content:"The editor keeps all of this original story while its frames change width and height. It flows through every frame without losing the final sentence.".into(),px:20.,frame:Some(TextFrame{size:Pt::new(180.,62.),..Default::default()}),..Default::default()}
    }

    #[test]
    fn threads_reflow_delete_middle_and_undo_round_trip() {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.text_px = 20.;
        let mut ids = vec![];
        for x in [20., 230., 440.] {
            studio.place_area_text(Bounds::from_min_size(Pt::new(x, 20.), Pt::new(180., 80.)));
            if ids.is_empty() {
                studio.type_insert(&run().content);
            }
            studio.commit_type_edit();
            ids.push(studio.selection[0]);
        }
        studio.thread_text_frames(ids[0], ids[1]).unwrap();
        studio.thread_text_frames(ids[1], ids[2]).unwrap();
        let text = |s: &crate::app::Studio, id: (usize, u64)| {
            let Geom::Text(t) = &s.doc.find_shape(id.0, id.1).unwrap().geom else {
                panic!()
            };
            t.clone()
        };
        assert!(text(&studio, ids[1]).content.is_empty());
        assert!(text(&studio, ids[1]).layout.as_ref().unwrap().visible_start > 0);
        let source = text(&studio, ids[0]).content;
        studio.selection = vec![ids[1]];
        studio.delete_selection();
        assert_eq!(text(&studio, ids[0]).thread.unwrap().next, Some(ids[2].1));
        assert_eq!(text(&studio, ids[2]).thread.unwrap().prev, Some(ids[0].1));
        assert_eq!(text(&studio, ids[0]).content, source);
        studio.undo();
        assert_eq!(text(&studio, ids[0]).thread.unwrap().next, Some(ids[1].1));
        let encoded = crate::project::encode(&studio.doc).unwrap();
        let restored = crate::project::decode(&encoded).unwrap();
        assert!(ids.iter().any(|id| {
            text(&studio, *id)
                .spans
                .iter()
                .any(|span| span.font.is_some() || span.px.is_some() || span.fill.is_some())
        }));
        assert!(encoded.contains("\"version\":14"));
        assert!(
            matches!(&restored.find_shape(ids[0].0,ids[0].1).unwrap().geom,Geom::Text(t) if t.content==source)
        );
    }

    #[test]
    fn typed_story_from_second_frame_edits_head() {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.text_px = 20.;
        studio.place_area_text(Bounds::from_min_size(Pt::ZERO, Pt::new(120., 50.)));
        studio.type_insert(&run().content);
        studio.commit_type_edit();
        let head = studio.selection[0];
        studio.place_area_text(Bounds::from_min_size(
            Pt::new(200., 0.),
            Pt::new(120., 150.),
        ));
        studio.commit_type_edit();
        let next = studio.selection[0];
        studio.thread_text_frames(head, next).unwrap();
        let point = if let Geom::Text(t) = &studio.doc.find_shape(next.0, next.1).unwrap().geom {
            t.layout.as_ref().unwrap().carets[0].1
        } else {
            panic!()
        };
        studio.begin_type_edit(next, point);
        assert_eq!(studio.type_edit.as_ref().unwrap().id, head.1);
        studio.type_insert("INSERTED ");
        assert!(
            matches!(&studio.doc.find_shape(head.0,head.1).unwrap().geom,Geom::Text(t) if t.content.contains("INSERTED"))
        );
    }

    fn threaded() -> (crate::app::Studio, Vec<(usize, u64)>, String) {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.text_px = 22.;
        let source="First frame story starts here and flows into the next frame with several paragraphs and every original word intact. The final frame should retain all remaining text through any deletion or conversion.".to_owned();
        let mut ids = vec![];
        for x in [0., 200., 400.] {
            studio.place_area_text(Bounds::from_min_size(Pt::new(x, 0.), Pt::new(160., 65.)));
            if ids.is_empty() {
                studio.type_insert(&source);
            } else {
                studio.type_insert("");
            }
            studio.commit_type_edit();
            ids.push(studio.selection[0]);
        }
        studio.thread_text_frames(ids[0], ids[1]).unwrap();
        studio.thread_text_frames(ids[1], ids[2]).unwrap();
        let source = text(&studio, ids[0]).content;
        (studio, ids, source)
    }

    fn text(studio: &crate::app::Studio, id: (usize, u64)) -> TypeRun {
        let Geom::Text(run) = &studio.doc.find_shape(id.0, id.1).unwrap().geom else {
            panic!()
        };
        run.clone()
    }

    #[test]
    fn removing_story_head_promotes_style_and_updates_every_follower() {
        let (mut studio, ids, source) = threaded();
        studio.selection = vec![ids[0]];
        studio.patch_type(|run| {
            run.px = 29.;
            run.tracking = 1.5;
            run.liga = false;
        });
        studio.delete_selection();
        let head = text(&studio, ids[1]);
        assert_eq!(head.content, source);
        assert_eq!(head.px, 29.);
        assert_eq!(head.tracking, 1.5);
        assert!(!head.liga);
        assert_eq!(head.thread.as_ref().unwrap().story, ids[1].1);
        assert_eq!(text(&studio, ids[2]).thread.unwrap().story, ids[1].1);
        studio.undo();
        assert_eq!(text(&studio, ids[0]).content, source);
    }

    #[test]
    fn converting_middle_frame_preserves_all_three_stories() {
        let (mut studio, ids, source) = threaded();
        studio.selection = vec![ids[1]];
        studio.convert_text_frame(false);
        let parts: Vec<_> = ids.iter().map(|&id| text(&studio, id)).collect();
        assert!(parts[1].frame.is_none());
        assert!(parts[1].thread.is_none());
        assert_eq!(
            parts
                .iter()
                .map(|run| run.content.as_str())
                .collect::<String>(),
            source
        );
        assert_eq!(parts[0].thread.as_ref().unwrap().next, None);
        assert_eq!(parts[2].thread.as_ref().unwrap().prev, None);
        assert_eq!(parts[2].thread.as_ref().unwrap().story, ids[2].1);
    }

    #[test]
    fn arbitrary_closed_outline_constrains_every_glyph_and_roundtrips() {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.text_px = 16.;
        let shape = Shape::new(
            Geom::Ellipse {
                center: Pt::new(160., 160.),
                radii: Pt::splat(100.),
            },
            Default::default(),
        );
        let id = shape.id;
        studio.doc.layers[1].kind.shapes_mut().unwrap().push(shape);
        studio.selection = vec![(1, id)];
        assert!(studio.can_text_inside_shape());
        studio.text_inside_shape();
        studio.type_insert(&"Typography flows inside a closed shape. ".repeat(12));
        studio.commit_type_edit();
        let (layer, id) = studio.selection[0];
        let Geom::Text(run) = &studio.doc.find_shape(layer, id).unwrap().geom else {
            panic!()
        };
        assert!(run.frame.as_ref().unwrap().contour.is_some());
        assert!(!run.contours.is_empty());
        assert!(
            run.contours
                .iter()
                .flatten()
                .all(|p| (*p - Pt::new(160., 160.)).length() <= 100.2)
        );
        let encoded = crate::project::encode(&studio.doc).unwrap();
        let restored = crate::project::decode(&encoded).unwrap();
        let Geom::Text(loaded) = &restored.find_shape(layer, id).unwrap().geom else {
            panic!()
        };
        assert_eq!(loaded.contours, run.contours);
    }

    #[test]
    fn changing_font_size_keeps_frame_edges_fixed() {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.place_area_text(Bounds::from_min_size(
            Pt::new(20., 30.),
            Pt::new(200., 100.),
        ));
        studio.type_insert("A stable frame");
        studio.commit_type_edit();
        let id = studio.selection[0];
        let before = studio.doc.find_shape(id.0, id.1).unwrap().geom.bbox();
        studio.patch_type(|run| run.px = 38.);
        let after = studio.doc.find_shape(id.0, id.1).unwrap().geom.bbox();
        assert_eq!(before, after);
    }

    #[test]
    fn follower_nonuniform_transform_preserves_rendered_tracking_and_pair_spacing() {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.text_px = 24.;
        studio.place_area_text(Bounds::from_min_size(Pt::new(10., 10.), Pt::new(140., 90.)));
        studio.type_insert(&"AVATAR AV continues through frames. ".repeat(8));
        studio.commit_type_edit();
        let head = studio.selection[0];
        if let Geom::Text(run) = &mut studio.doc.find_shape_mut(head.0, head.1).unwrap().geom {
            run.tracking = 2.;
            run.set_character_style(0, 3, |span| span.tracking = Some(100.));
            run.set_character_style(4, 8, |span| span.tracking = Some(-40.));
            run.set_character_style(2, 5, |span| span.hscale = Some(125.));
            run.manual_kern.insert(1, -80.);
            run.manual_kern.insert(7, 120.);
        }
        studio.place_area_text(Bounds::from_min_size(
            Pt::new(200., 10.),
            Pt::new(140., 90.),
        ));
        studio.commit_type_edit();
        let tail = studio.selection[0];
        studio.thread_text_frames(head, tail).unwrap();
        let Geom::Text(original) = &studio.doc.find_shape(head.0, head.1).unwrap().geom else {
            panic!()
        };
        let mut original = original.clone();
        original.frame = None;
        original.layout = None;
        original.wrap_width = None;
        let before = crate::text::compose(&original);
        let bounds = studio.doc.find_shape(tail.0, tail.1).unwrap().geom.bbox();
        studio.transform_shape_with_text_scale(
            tail.0,
            tail.1,
            Bounds::from_min_size(
                bounds.min,
                Pt::new(bounds.width() * 2., bounds.height() * 1.5),
            ),
        );
        let Geom::Text(transformed) = &studio.doc.find_shape(head.0, head.1).unwrap().geom else {
            panic!()
        };
        let mut transformed = transformed.clone();
        transformed.frame = None;
        transformed.layout = None;
        transformed.wrap_width = None;
        let after = crate::text::compose(&transformed);
        assert_eq!(before.len(), after.len());
        for (before, after) in before.iter().zip(after.iter()) {
            assert_eq!(before.glyphs.len(), after.glyphs.len());
            for (a, b) in before.glyphs.iter().zip(&after.glyphs) {
                assert_eq!(a.id, b.id);
                assert!(
                    (b.x - a.x * 2.).abs() < 0.01,
                    "glyph {} spacing drift: {}",
                    a.cluster,
                    b.x - a.x * 2.
                );
                assert!((b.advance - a.advance * 2.).abs() < 0.01);
            }
        }
        let reopened =
            crate::project::decode(&crate::project::encode(&studio.doc).unwrap()).unwrap();
        for target in [head, tail] {
            let Geom::Text(saved) = &studio.doc.find_shape(target.0, target.1).unwrap().geom else {
                panic!()
            };
            let Geom::Text(loaded) = &reopened.find_shape(target.0, target.1).unwrap().geom else {
                panic!()
            };
            assert_eq!(saved.spans, loaded.spans);
            assert_eq!(saved.manual_kern, loaded.manual_kern);
            assert_eq!(saved.contours.len(), loaded.contours.len());
            for (a, b) in saved.contours.iter().zip(&loaded.contours) {
                assert_eq!(a.len(), b.len());
                for (a, b) in a.iter().zip(b) {
                    assert!((*a - *b).length() < 0.001);
                }
            }
        }
    }

    #[test]
    fn follower_transform_scales_story_once_and_undo_restores_bounds_and_type() {
        let mut studio = crate::app::Studio::new();
        studio.active_layer = Some(1);
        studio.text_px = 20.;
        studio.place_area_text(Bounds::from_min_size(Pt::new(10., 10.), Pt::new(140., 90.)));
        studio.type_insert(&"A long story continues across a frame. ".repeat(12));
        studio.commit_type_edit();
        let head = studio.selection[0];
        studio.place_area_text(Bounds::from_min_size(
            Pt::new(200., 10.),
            Pt::new(140., 90.),
        ));
        studio.type_insert("");
        studio.commit_type_edit();
        let tail = studio.selection[0];
        studio.thread_text_frames(head, tail).unwrap();
        let before = studio.doc.find_shape(tail.0, tail.1).unwrap().geom.bbox();
        let source_before = studio.doc.find_shape(head.0, head.1).unwrap().geom.bbox();
        studio.transform_shape_with_text_scale(
            tail.0,
            tail.1,
            Bounds::from_min_size(before.min, before.size() * 2.),
        );
        let Geom::Text(head_run) = &studio.doc.find_shape(head.0, head.1).unwrap().geom else {
            panic!()
        };
        assert_eq!(head_run.px, 40.);
        assert_eq!(head_run.frame.as_ref().unwrap().size, source_before.size());
        let Geom::Text(tail_run) = &studio.doc.find_shape(tail.0, tail.1).unwrap().geom else {
            panic!()
        };
        assert_eq!(
            tail_run
                .layout
                .as_ref()
                .unwrap()
                .visible_run
                .as_ref()
                .unwrap()
                .px,
            40.
        );
        assert!(tail_run.content.is_empty());
        studio.undo();
        let Geom::Text(head_run) = &studio.doc.find_shape(head.0, head.1).unwrap().geom else {
            panic!()
        };
        assert_eq!(head_run.px, 20.);
        assert_eq!(
            studio.doc.find_shape(tail.0, tail.1).unwrap().geom.bbox(),
            before
        );
    }
}
