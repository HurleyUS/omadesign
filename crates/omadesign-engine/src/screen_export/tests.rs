use super::*;
use crate::ml::NoProgress;

#[test]
fn craft_export_sizing_reference_grammar_aspect_ratio_and_legacy_wire() {
    let doc = Document::new("Pixels", 80., 60., 96.);
    for (text, expected, dimensions) in [
        (" 0.5X ", Resolution::Scale(0.5), (40, 30)),
        ("1.5", Resolution::Scale(1.5), (120, 90)),
        ("512w", Resolution::Width(512.), (512, 384)),
        ("512h", Resolution::Height(512.), (683, 512)),
        ("144PPI", Resolution::Ppi(144.), (120, 90)),
    ] {
        let size = Resolution::parse(text).unwrap();
        assert_eq!(size, expected);
        assert_eq!(
            export::dimensions_scaled(
                &Source::Document(doc.clone()),
                Row::default().settings(),
                size.options(&doc).unwrap()
            )
            .unwrap(),
            dimensions
        );
    }
    for text in ["", "0x", "-1w", "NaN", "infppi", "3px", "w", "1e999x"] {
        assert!(Resolution::parse(text).is_err(), "{text}");
    }
    let original = r#"{"id":1,"scale":1,"format":"Png","suffix":""}"#;
    let mut row: Row = serde_json::from_str(original).unwrap();
    assert_eq!(serde_json::to_string(&row).unwrap(), original);
    row.set_resolution(Resolution::Scale(1.5));
    assert_eq!(row.scale, 1);
    assert_eq!(row.export_resolution, Some(Resolution::Scale(1.5)));
    row.set_resolution(Resolution::Scale(2.));
    assert!(row.export_resolution.is_none());
    assert_eq!(row.scale, 2);
    let mut invalid = doc;
    invalid.dpi = 0.;
    assert!(Resolution::Ppi(144.).options(&invalid).is_err());
}

#[test]
fn craft_screen_export_retained_list_markers_and_deleted_nested_fields_require_reader29() {
    for path in [
        "/screen_export",
        "/screen_export/rows/0/scale",
        "/@compositions/42/document/screen_export/assets/0/name",
    ] {
        for cell in [
            serde_json::json!("Object"),
            serde_json::json!("List"),
            serde_json::json!({"Value":null}),
            serde_json::json!({"Value":"retained"}),
        ] {
            for in_base in [true, false] {
                let mut replica = serde_json::json!({"session":"retained-assets","actor":"a","base":{},"changes":[]});
                if in_base {
                    replica["base"][path] = cell.clone();
                } else {
                    replica["changes"] = serde_json::json!([
                        {"id":{"actor":"a","seq":1},"clock":1,"seen":{},"edit":{"type":"write","writes":[{"path":path,"value":cell}]}},
                        {"id":{"actor":"a","seq":2},"clock":2,"seen":{},"edit":{"type":"toggle","target":{"actor":"a","seq":1},"enabled":false}}
                    ]);
                }
                let mut document = Document::new("Retained assets", 10., 10., 96.);
                document.collaboration = Some(serde_json::from_value(replica).unwrap());
                let text = crate::project::encode(&document).unwrap();
                let mut envelope: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert_eq!(envelope["version"], 29, "{path}, {in_base}");
                envelope["version"] = 28.into();
                assert!(
                    crate::project::validate_retained_json(&envelope.to_string())
                        .unwrap_err()
                        .contains("requires version 29")
                );
                assert!(
                    document
                        .collaboration
                        .as_ref()
                        .unwrap()
                        .protocol_requirement()
                        .is_err()
                );
            }
        }
    }
}

#[test]
fn craft_screen_export_graph_overflow_has_an_explicit_asset_bounds_refusal() {
    let (doc,_)=crate::formats::svg::read(r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><defs><filter id="blur"><feGaussianBlur stdDeviation="2"/></filter></defs><g filter="url(#blur)"><rect x="10" y="10" width="20" height="20" fill="#f00"/></g></svg>"##,"Graph asset").unwrap();
    let (layer, shape) = doc
        .layers
        .iter()
        .find_map(|layer| {
            layer
                .kind
                .shapes()
                .and_then(|s| s.first())
                .map(|s| (layer.id, s.id))
        })
        .unwrap();
    let asset = Asset {
        id: 100,
        name: "Graph".into(),
        objects: vec![Object { layer, shape }],
    };
    assert!(
        asset
            .document(&doc)
            .unwrap_err()
            .contains("SVG filter graphs")
    );
    assert!(crate::export::encode(&Source::Document(doc), Default::default(), &NoProgress).is_ok());
}

#[test]
fn craft_export_options_quality_changes_size_and_png8_quantizes_many_colors() {
    let mut big = image::RgbaImage::new(64, 64);
    for (x, y, p) in big.enumerate_pixels_mut() {
        *p = image::Rgba([(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8, 255]);
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(big.clone())
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let low = transcode::jpeg(&png, 10, None).unwrap();
    let high = transcode::jpeg(&png, 100, None).unwrap();
    assert!(low.len() < high.len());
    let p8 = transcode::variant(&png, transcode::Variant::Png8).unwrap();
    let back = image::load_from_memory(&p8).unwrap().to_rgba8();
    let mut colors: Vec<_> = back.pixels().map(|p| p.0).collect();
    colors.sort_unstable();
    colors.dedup();
    assert!(colors.len() <= 256);
    let error: u64 = back
        .pixels()
        .zip(big.pixels())
        .map(|(a, b)| (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>())
        .sum();
    assert!(
        error / (64 * 64 * 3) < 8,
        "median cut stays close: {}",
        error / (64 * 64 * 3)
    );
}
