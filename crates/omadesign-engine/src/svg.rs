//! SVG export of the current document.

mod appearance;
use crate::color::Rgba;
use crate::document::{Document, Fill, Layer, LayerKind, Shape};
use crate::geom::{Bounds, Geom, Pt};

fn path_data(shape: &Shape) -> String {
    match &shape.geom {
        Geom::Path { anchors, closed } => crate::geom::path_svg_d(anchors, *closed),
        Geom::Paths { paths, .. } => paths
            .iter()
            .map(|p| crate::geom::path_svg_d(&p.anchors, p.closed))
            .collect::<Vec<_>>()
            .join(" "),
        Geom::Ellipse { .. } => {
            let Geom::Path { anchors, closed } = shape.geom.to_path() else {
                unreachable!()
            };
            crate::geom::path_svg_d(&anchors, closed)
        }
        Geom::Line { a, b } => format!("M {:.3} {:.3} L {:.3} {:.3}", a.x, a.y, b.x, b.y),
        Geom::Rect { origin, size, .. } => {
            let pts = crate::geom::rounded_rect_corners(*origin, *size, shape.effective_corners());
            poly_d(&pts, true)
        }
        _ => {
            let mut d = String::new();
            for pts in shape.geom.contours(96) {
                if pts.len() < 2 {
                    continue;
                }
                d.push_str(&poly_d(&pts, shape.geom.is_closed()));
                d.push(' ');
            }
            d.trim().to_string()
        }
    }
}

fn poly_d(pts: &[Pt], closed: bool) -> String {
    if pts.len() < 2 {
        return String::new();
    }
    let mut d = format!("M {:.3} {:.3}", pts[0].x, pts[0].y);
    for p in pts.iter().skip(1) {
        d.push_str(&format!(" L {:.3} {:.3}", p.x, p.y));
    }
    if closed {
        d.push_str(" Z");
    }
    d
}

fn xf_attr(shape: &Shape) -> String {
    if shape.rotation.abs() < 1e-5 {
        return String::new();
    }
    let c = shape.geom.bbox().center();
    format!(
        " transform=\"rotate({:.4} {:.3} {:.3})\"",
        shape.rotation.to_degrees(),
        c.x,
        c.y
    )
}

fn rgba_css(c: Rgba) -> String {
    c.css()
}

fn hex_css(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

fn svg_color(c: Rgba) -> String {
    if c.a == 255 { hex_css(c) } else { rgba_css(c) }
}

fn pixel_image(
    pixels: &crate::document::Pixels,
    transform: tiny_skia::Transform,
) -> Result<String, String> {
    let png = pixels
        .to_pixmap()
        .ok_or("Invalid image pixels in SVG export")?
        .encode_png()
        .map_err(|error| format!("Could not encode SVG image: {error}"))?;
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png);
    Ok(format!(
        "  <image href=\"data:image/png;base64,{b64}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" transform=\"matrix({:.6} {:.6} {:.6} {:.6} {:.6} {:.6})\"/>\n",
        pixels.w,
        pixels.h,
        transform.sx,
        transform.ky,
        transform.kx,
        transform.sy,
        transform.tx,
        transform.ty,
    ))
}

fn write_layer_mask(defs: &mut String, layer: &Layer) -> Result<Option<String>, String> {
    let Some(mask) = &layer.mask else {
        return Ok(None);
    };
    let transform = crate::compositor::layer_pixel_transform(layer);
    let mut corners = [
        tiny_skia::Point::from_xy(0.0, 0.0),
        tiny_skia::Point::from_xy(mask.w as f32, 0.0),
        tiny_skia::Point::from_xy(mask.w as f32, mask.h as f32),
        tiny_skia::Point::from_xy(0.0, mask.h as f32),
    ];
    transform.map_points(&mut corners);
    let mut bounds = Bounds::from_pt(Pt::new(corners[0].x, corners[0].y));
    for point in &corners[1..] {
        bounds.union_pt(Pt::new(point.x, point.y));
    }
    let bounds = bounds.inflate(1.0);
    let id = format!("oma-mask-{}", layer.id);
    defs.push_str(&format!(
        "<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" mask-type=\"luminance\" color-interpolation=\"sRGB\" x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"{:.3}\">\n",
        bounds.min.x,bounds.min.y,bounds.width(),bounds.height(),
    ));
    defs.push_str(&pixel_image(mask, transform)?);
    defs.push_str("</mask>\n");
    Ok(Some(id))
}

fn layer_bounds(layer: &Layer) -> Option<Bounds> {
    match &layer.kind {
        LayerKind::Vector { shapes } => {
            let mut b: Option<Bounds> = None;
            for s in shapes {
                if !s.visible || s.guide {
                    continue;
                }
                let sb = s.world_bbox();
                b = Some(match b {
                    None => sb,
                    Some(acc) => acc.union(sb),
                });
            }
            b
        }
        LayerKind::Raster { .. } => layer.kind.raster_bounds().or_else(|| {
            layer.kind.pixels().map(|pixels| {
                Bounds::from_min_size(Pt::ZERO, Pt::new(pixels.w as f32, pixels.h as f32))
            })
        }),
    }
}

fn stop_color(c: Rgba) -> String {
    if c.a == 255 {
        hex_css(c)
    } else {
        format!("{}\" stop-opacity=\"{:.3}", hex_css(c), c.a as f32 / 255.0)
    }
}

fn gradient_reference(
    defs: &mut String,
    grad_id: &mut usize,
    gradient: &crate::gradient::Gradient,
    shape: &Shape,
    padding: f32,
) -> String {
    use crate::gradient::GradientKind;
    *grad_id += 1;
    let id = format!("g{grad_id}");
    let mut gradient = gradient.clone();
    gradient.normalize();
    let (a, b) = gradient.endpoints(shape.geom.bbox());
    if matches!(gradient.kind, GradientKind::Shape | GradientKind::Conic) {
        if let Some((image, bounds)) = crate::gradient::texture(&gradient, shape, padding, 2.)
            && let Ok(png) = image.encode_png()
        {
            let data = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png);
            defs.push_str(&format!("<pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" patternTransform=\"translate({} {})\" x=\"0\" y=\"0\" width=\"{}\" height=\"{}\"><image href=\"data:image/png;base64,{data}\" x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\"/></pattern>\n",bounds.min.x,bounds.min.y,bounds.width(),bounds.height(),bounds.width(),bounds.height()));
        }
    } else {
        let tag = if gradient.kind == GradientKind::Linear {
            "linearGradient"
        } else {
            "radialGradient"
        };
        let geometry = if gradient.kind == GradientKind::Linear {
            format!(
                "x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                a.x, a.y, b.x, b.y
            )
        } else if gradient.radial_axis.is_none()
            && gradient.focal == [0., 0.]
            && gradient.inner_radius == 0.
        {
            format!(
                "cx=\"{}\" cy=\"{}\" r=\"{}\"",
                a.x,
                a.y,
                (b - a).length().max(0.001)
            )
        } else {
            format!(
                "cx=\"0\" cy=\"0\" r=\"1\" fx=\"{}\" fy=\"{}\" fr=\"{}\" gradientTransform=\"matrix({} {} {} {} {} {})\"",
                gradient.focal[0],
                gradient.focal[1],
                gradient.inner_radius,
                gradient.radial_transform(shape.geom.bbox()).sx,
                gradient.radial_transform(shape.geom.bbox()).ky,
                gradient.radial_transform(shape.geom.bbox()).kx,
                gradient.radial_transform(shape.geom.bbox()).sy,
                a.x,
                a.y
            )
        };
        defs.push_str(&format!(
            "<{tag} id=\"{id}\" gradientUnits=\"userSpaceOnUse\" spreadMethod=\"{}\" {geometry}>",
            gradient.spread.svg()
        ));
        for stop in &gradient.stops {
            defs.push_str(&format!(
                "<stop offset=\"{:.6}\" stop-color=\"{}\"/>",
                stop.offset,
                stop_color(stop.color)
            ));
        }
        defs.push_str(&format!("</{tag}>\n"));
    }
    format!("url(#{id})")
}

fn fill_reference(defs: &mut String, grad_id: &mut usize, fill: &Fill, shape: &Shape) -> String {
    use crate::gradient::{Gradient, GradientKind};
    match fill {
        Fill::Pattern(pattern) => {
            *grad_id += 1;
            pattern.append_definition(defs, &format!("g{grad_id}-"), shape.geom.bbox())
        }
        Fill::Solid(color) => svg_color(*color),
        Fill::None => "none".into(),
        Fill::Gradient(gradient) => gradient_reference(defs, grad_id, gradient, shape, 0.),
        Fill::Linear { from, to, c0, c1 } => {
            let mut gradient = Gradient::new(GradientKind::Linear, *c0, *c1);
            gradient.from = *from;
            gradient.to = *to;
            gradient_reference(defs, grad_id, &gradient, shape, 0.)
        }
        Fill::Radial { c0, c1 } => {
            let mut gradient = Gradient::new(GradientKind::Radial, *c0, *c1);
            if shape.geom.bbox().height() > shape.geom.bbox().width() {
                gradient.to = [0.5, 1.];
            }
            gradient_reference(defs, grad_id, &gradient, shape, 0.)
        }
    }
}

/// Keep paint opacity separate from its vector definitions.
/// Args: native paint. Returns its opacity multiplier outside color stops.
pub(crate) fn paint_opacity(fill: &Fill) -> f32 {
    match fill {
        Fill::Pattern(pattern) => pattern.opacity.clamp(0., 1.),
        _ => 1.,
    }
}

/// Encode native character paint through the shared SVG gradient writer.
/// Args: native fill, document bounds, unique ID, document-to-type matrix and glyph contours. Returns local SVG definitions.
pub(crate) fn type_paint_definition(
    fill: &Fill,
    bounds: Bounds,
    id: &str,
    inverse: tiny_skia::Transform,
    contours: &[Vec<Pt>],
) -> String {
    let geom = if contours.is_empty() {
        Geom::Rect {
            origin: bounds.min,
            size: bounds.size(),
            radius: 0.,
        }
    } else {
        Geom::Poly {
            contours: contours.to_vec(),
            winding: true,
        }
    };
    let shape = Shape::new(
        geom,
        crate::document::Style {
            fill: fill.clone(),
            stroke: None,
        },
    );
    let mut definitions = String::new();
    let reference = fill_reference(&mut definitions, &mut 0, fill, &shape);
    let Some(generated) = reference
        .strip_prefix("url(#")
        .and_then(|s| s.strip_suffix(')'))
    else {
        return definitions;
    };
    let header = r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink">"#;
    let wrapped = format!("{header}{definitions}</svg>");
    let Ok(xml) = roxmltree::Document::parse(&wrapped) else {
        return definitions;
    };
    let Some(node) = xml
        .descendants()
        .find(|n| n.attribute("id") == Some(generated))
    else {
        return definitions;
    };
    let attribute = if node.tag_name().name() == "pattern" {
        "patternTransform"
    } else {
        "gradientTransform"
    };
    let matrix = crate::svg_source::matrix(inverse);
    let escape = |value: &str| {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
    };
    let local =
        |range: std::ops::Range<usize>| range.start - header.len()..range.end - header.len();
    let mut edits = Vec::new();
    if let Some(attr) = node.attributes().find(|a| a.name() == "id") {
        edits.push((local(attr.range_value()), escape(id)));
    }
    if let Some(attr) = node.attributes().find(|a| a.name() == attribute) {
        edits.push((
            local(attr.range_value()),
            escape(&format!("{matrix} {}", attr.value())),
        ));
    } else {
        let position = node.range().start + 1 + node.tag_name().name().len() - header.len();
        edits.push((position..position, format!(" {attribute}=\"{matrix}\"")));
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, replacement) in edits {
        definitions.replace_range(range, &replacement);
    }
    definitions
}

fn object_mask_definition(defs: &mut String, shape: &Shape) -> Option<String> {
    let mask = shape.mask.as_ref()?;
    let mut local = shape.clone();
    local.rotation = 0.;
    let image = pixel_image(mask, crate::compositor::shape_mask_transform(&local)).ok()?;
    let id = format!("oma-object-mask-{}", shape.id);
    let b = shape.geom.bbox();
    defs.push_str(&format!("<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" mask-type=\"luminance\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\">{image}</mask>",b.min.x,b.min.y,b.width(),b.height()));
    Some(id)
}

fn write_shape(
    body: &mut String,
    defs: &mut String,
    grad_id: &mut usize,
    shape: &Shape,
    extra: &str,
    text_as_paths: bool,
    embedded: Option<&crate::text::svg_fonts::Embedded>,
) {
    let text_as_paths =
        text_as_paths || embedded.is_some_and(|fonts| fonts.outlined.contains(&shape.id));
    if shape.mask.is_some() {
        let mut plain = shape.clone();
        plain.mask = None;
        let mut nested = String::new();
        write_shape(
            &mut nested,
            defs,
            grad_id,
            &plain,
            "",
            text_as_paths,
            embedded,
        );
        if let Some(id) = object_mask_definition(defs, shape) {
            body.push_str(&format!(
                "<g{extra}><g mask=\"url(#{id})\">{nested}</g></g>"
            ));
        }
        return;
    }
    if let Some(stroke) = &shape.style.stroke
        && shape.geom.is_closed()
        && stroke.alignment != crate::document::StrokeAlignment::Center
    {
        let id = format!("oma-stroke-position-{}", shape.id);
        let b = shape.geom.bbox().inflate(stroke.width * 6. + 2.);
        let (background, foreground) =
            if stroke.alignment == crate::document::StrokeAlignment::Inside {
                ("black", "white")
            } else {
                ("white", "black")
            };
        let rule = if matches!(
            shape.geom,
            Geom::Poly { winding: true, .. } | Geom::Paths { winding: true, .. }
        ) {
            "nonzero"
        } else {
            "evenodd"
        };
        defs.push_str(&format!("<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{background}\"/><path d=\"{}\" fill=\"{foreground}\" fill-rule=\"{rule}\"/></mask>", b.min.x,b.min.y,b.width(),b.height(), b.min.x,b.min.y,b.width(),b.height(),path_data(shape)));
        let mut plain = shape.clone();
        plain.style.stroke = None;
        plain.opacity = 1.;
        plain.blend = crate::color::Blend::Normal;
        let mut fill = String::new();
        write_shape(
            &mut fill,
            defs,
            grad_id,
            &plain,
            "",
            text_as_paths,
            embedded,
        );
        plain.style.fill = Fill::None;
        plain.layout.image = None;
        let mut centered = stroke.clone();
        centered.alignment = crate::document::StrokeAlignment::Center;
        centered.width *= 2.;
        plain.style.stroke = Some(centered);
        let mut edge = String::new();
        write_shape(
            &mut edge,
            defs,
            grad_id,
            &plain,
            &format!(" mask=\"url(#{id})\""),
            text_as_paths,
            embedded,
        );
        edge = edge.replace(
            &format!("id=\"oma-{}\"", shape.id),
            &format!("id=\"oma-stroke-{}\"", shape.id),
        );
        body.push_str(&format!(
            "<g{extra} opacity=\"{}\" style=\"mix-blend-mode:{}\">{fill}{edge}</g>",
            shape.opacity,
            shape.blend.css()
        ));
        return;
    }
    if let Some(image) = &shape.layout.image
        && let Ok(pixels) = crate::layout_images::pixmap(image) {
            let b = shape.geom.bbox();
            let placed = crate::layout_images::placement(
                b,
                Pt::new(pixels.width() as f32, pixels.height() as f32),
                image.fit,
                image.focal,
            );
            let mut background = shape.clone();
            background.layout.image = None;
            background.opacity = 1.;
            background.blend = crate::color::Blend::Normal;
            background.rotation = 0.;
            background.style.stroke = None;
            body.push_str(&format!(
                "<g{extra} opacity=\"{:.4}\" style=\"mix-blend-mode:{}\"{}>",
                shape.opacity,
                shape.blend.css(),
                if shape.visible {
                    ""
                } else {
                    " visibility=\"hidden\""
                }
            ));
            write_shape(
                body,
                defs,
                grad_id,
                &background,
                "",
                text_as_paths,
                embedded,
            );
            let clip_id = format!("oma-image-clip-{}", shape.id);
            defs.push_str(&format!("<clipPath id=\"{clip_id}\" clipPathUnits=\"userSpaceOnUse\"><path d=\"{}\"/></clipPath>",path_data(&background)));
            body.push_str(&format!("<image href=\"data:image/png;base64,{}\" x=\"{:.4}\" y=\"{:.4}\" width=\"{:.4}\" height=\"{:.4}\" preserveAspectRatio=\"none\" clip-path=\"url(#{clip_id})\"/>",image.data,placed.min.x,placed.min.y,placed.width(),placed.height()));
            if shape.style.stroke.is_some() {
                background.style.fill = Fill::None;
                background.style.stroke = shape.style.stroke.clone();
                let mut stroke = String::new();
                write_shape(
                    &mut stroke,
                    defs,
                    grad_id,
                    &background,
                    "",
                    text_as_paths,
                    embedded,
                );
                body.push_str(&stroke.replace(
                    &format!("id=\"oma-{}\"", shape.id),
                    &format!("id=\"oma-image-stroke-{}\"", shape.id),
                ));
            }
            body.push_str("</g>");
            return;
        }
    let extra = format!(
        " inkscape:label=\"{}\" style=\"mix-blend-mode:{}\"{}{}",
        xml_escape(&shape.name),
        shape.blend.css(),
        if shape.visible {
            ""
        } else {
            " visibility=\"hidden\""
        },
        extra
    );
    if let Geom::Text(run) = &shape.geom
        && !embedded.is_some_and(|fonts| fonts.fragments.contains_key(&shape.id))
        && run.svg_text.is_some()
    {
        let painted;
        let run = if shape.style.fill != run.svg_text.as_ref().unwrap().base_fill {
            painted = crate::text::svg_type::object_paint(run, &shape.style.fill);
            &painted
        } else {
            run
        };
        body.push_str(&format!("<g opacity=\"{}\"{extra}>", shape.opacity));
        if let Some(fragment) = crate::text::svg_type::export_fragment(
            run,
            shape.id,
            text_as_paths
                || !run.font_variations.is_empty()
                || run
                    .spans
                    .iter()
                    .any(|s| s.font_variations.as_ref().is_some_and(|v| !v.is_empty())),
        ) {
            body.push_str(&fragment);
        }
        if shape.style.stroke.is_some() {
            let mut native = Shape::new(
                Geom::Poly {
                    contours: run.contours.clone(),
                    winding: true,
                },
                shape.style.clone(),
            );
            native.style.fill = Fill::None;
            write_shape(body, defs, grad_id, &native, "", true, embedded);
        }
        body.push_str("</g>");
        return;
    }
    if let Geom::Text(run) = &shape.geom
        && !embedded.is_some_and(|fonts| fonts.fragments.contains_key(&shape.id))
        && crate::text::has_character_paint(run)
    {
        body.push_str(&format!("<g opacity=\"{}\"{extra}>", shape.opacity));
        for (index, (fill, contours)) in crate::text::paint_groups(run, &shape.style.fill)
            .into_iter()
            .enumerate()
        {
            if fill.is_none() {
                continue;
            }
            let part = Shape::new(
                Geom::Poly {
                    contours,
                    winding: true,
                },
                shape.style.clone(),
            );
            let id = format!("oma-type-paint-{}-{index}", shape.id);
            defs.push_str(&format!("<clipPath id=\"{id}\" clipPathUnits=\"userSpaceOnUse\"><path d=\"{}\" clip-rule=\"nonzero\"/></clipPath>",path_data(&part)));
            let bounds = part.geom.bbox();
            let paint = fill_reference(defs, grad_id, &fill, shape);
            body.push_str(&format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{paint}\" fill-opacity=\"{}\" clip-path=\"url(#{id})\"/>",bounds.min.x-1.,bounds.min.y-1.,bounds.width()+2.,bounds.height()+2.,paint_opacity(&fill)));
        }
        if shape.style.stroke.is_some() {
            let mut stroke = Shape::new(
                Geom::Poly {
                    contours: run.contours.clone(),
                    winding: true,
                },
                shape.style.clone(),
            );
            stroke.style.fill = Fill::None;
            write_shape(body, defs, grad_id, &stroke, "", true, embedded);
        }
        body.push_str("</g>");
        return;
    }
    let fill_attr = match &shape.style.fill {
        Fill::Gradient(g) => format!(
            "fill=\"{}\"",
            gradient_reference(defs, grad_id, g, shape, 0.)
        ),
        Fill::Pattern(pattern) => {
            *grad_id += 1;
            let reference = pattern.append_definition(
                defs,
                &format!("oma-pattern-{grad_id}-"),
                shape.geom.bbox(),
            );
            format!("fill=\"{reference}\" fill-opacity=\"{}\"", pattern.opacity)
        }
        Fill::None => "fill=\"none\"".to_string(),
        Fill::Solid(c) => format!("fill=\"{}\"", svg_color(*c)),
        Fill::Linear { from, to, c0, c1 } => {
            *grad_id += 1;
            let id = format!("g{grad_id}");
            let b = shape.geom.bbox();
            let (w, h) = (b.width().max(1e-3), b.height().max(1e-3));
            let (x1, y1) = (b.min.x + from[0] * w, b.min.y + from[1] * h);
            let (x2, y2) = (b.min.x + to[0] * w, b.min.y + to[1] * h);
            defs.push_str(&format!(
                "<linearGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient>\n",
                stop_color(*c0),
                stop_color(*c1)
            ));
            format!("fill=\"url(#{id})\"")
        }
        Fill::Radial { c0, c1 } => {
            *grad_id += 1;
            let id = format!("g{grad_id}");
            let b = shape.geom.bbox();
            let c = b.center();
            let r = b.width().max(b.height()) * 0.5;
            defs.push_str(&format!(
                "<radialGradient id=\"{id}\" cx=\"{:.2}\" cy=\"{:.2}\" r=\"{:.2}\" gradientUnits=\"userSpaceOnUse\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></radialGradient>\n",
                c.x, c.y, r, stop_color(*c0), stop_color(*c1)
            ));
            format!("fill=\"url(#{id})\"")
        }
    };
    let stroke_attr = match &shape.style.stroke {
        Some(s) if s.width > 0.0 => {
            let dash = s
                .dash
                .map(|(a, b)| {
                    let offset = if s.dash_offset.abs() > 0.01 {
                        format!(" stroke-dashoffset=\"{:.2}\"", s.dash_offset)
                    } else {
                        String::new()
                    };
                    format!(" stroke-dasharray=\"{a} {b}\"{offset}")
                })
                .unwrap_or_default();
            format!(
                " stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\"{dash}",
                s.gradient
                    .as_ref()
                    .map(|g| gradient_reference(defs, grad_id, g, shape, s.width * 0.5 + 1.))
                    .unwrap_or_else(|| svg_color(s.color)),
                s.width,
                s.cap.name().to_ascii_lowercase(),
                s.join.name().to_ascii_lowercase()
            )
        }
        _ => String::new(),
    };
    if let Some(fragment) = embedded.and_then(|fonts| fonts.fragments.get(&shape.id)) {
        body.push_str(&format!(
            "<g id=\"oma-{}\" {fill_attr} opacity=\"{}\"{extra}>{fragment}",
            shape.id, shape.opacity
        ));
        if let Geom::Text(run) = &shape.geom
            && shape.style.stroke.is_some()
        {
            let mut stroke = Shape::new(
                Geom::Poly {
                    contours: run.contours.clone(),
                    winding: true,
                },
                shape.style.clone(),
            );
            stroke.style.fill = Fill::None;
            write_shape(body, defs, grad_id, &stroke, "", true, None);
        }
        body.push_str("</g>");
        return;
    }
    // Animation and portable project faces use glyph outlines: an SVG recipient
    // may not have the brand font. Text stays editable in the original document.
    if let Geom::Text(run) = &shape.geom
        && !text_as_paths
        && run.transform.is_none()
        && run.on_path.is_none()
        && run.frame.is_none()
        && !run.font.starts_with("omatype:")
        && run.paragraphs.is_empty()
        && !matches!(run.align, crate::geom::TextAlign::Justify { .. })
        && !run.content.contains('\u{ad}')
        && run.spans.is_empty()
        && run.features.is_empty()
        && run.manual_kern.is_empty()
        && run.font_variations.is_empty()
    {
        let family = crate::text::label_for(&run.font);
        body.push_str(&format!("  <text id=\"oma-{}\" font-family=\"{}\" font-size=\"{:.2}\" {fill_attr}{stroke_attr} opacity=\"{:.3}\"{extra} xml:space=\"preserve\">",shape.id,xml_escape(&family),run.px,shape.opacity));
        for line in crate::text::compose(run).iter() {
            // Absolute character positions preserve wrapping and justification.
            let positions = line
                .text
                .chars()
                .enumerate()
                .map(|(i, _)| format!("{:.3}", run.origin.x + line.caret_x(line.start + i)))
                .collect::<Vec<_>>()
                .join(" ");
            body.push_str(&format!(
                "<tspan x=\"{positions}\" y=\"{:.3}\">{}</tspan>",
                run.origin.y + line.baseline,
                xml_escape(&line.text.replace('\u{ad}', ""))
            ));
        }
        body.push_str("</text>\n");
        return;
    }
    if let Geom::Ellipse { center, radii } = &shape.geom {
        body.push_str(&format!(
            "  <ellipse id=\"oma-{}\" cx=\"{:.3}\" cy=\"{:.3}\" rx=\"{:.3}\" ry=\"{:.3}\" {fill_attr}{stroke_attr} opacity=\"{:.3}\"{extra}/>\n",
            shape.id, center.x, center.y, radii.x.abs(), radii.y.abs(), shape.opacity
        ));
        return;
    }
    if let Geom::Rect {
        origin,
        size,
        radius,
    } = &shape.geom
    {
        let corners = shape.effective_corners();
        if corners.iter().all(|c| *c < 0.5) && *radius < 0.5 {
            body.push_str(&format!(
                "  <rect id=\"oma-{}\" x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"{:.3}\" {fill_attr}{stroke_attr} opacity=\"{:.3}\"{extra}/>\n",
                shape.id,
                origin.x.min(origin.x + size.x),
                origin.y.min(origin.y + size.y),
                size.x.abs(),
                size.y.abs(),
                shape.opacity
            ));
            return;
        }
    }
    let d = path_data(shape);
    if d.is_empty() {
        return;
    }
    let rule = match &shape.geom {
        Geom::Poly { winding: true, .. } | Geom::Paths { winding: true, .. } => "",
        _ => " fill-rule=\"evenodd\"",
    };
    body.push_str(&format!(
        "  <path id=\"oma-{}\" d=\"{d}\" {fill_attr}{stroke_attr}{rule} opacity=\"{:.3}\"{extra}/>\n",
        shape.id,
        shape.opacity
    ));
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn export(doc: &Document) -> Result<String, String> {
    if crate::deep_color::has_native(doc) {
        return Err("This exchange writer cannot preserve native pixel or mask samples. Export PSD, PSB, TIFF or an explicit 8-bit document copy.".into());
    }
    if !doc.motion.compositions.is_empty() || doc.motion.scene3d.is_some() {
        return Err("CompositionUnsupported: SVG cannot preserve nested composition timing; use Lottie, motion project or raster animation".into());
    }
    export_inner(doc, false, false, false)
}

/// Export editable Unicode text with its permitted OpenType fonts included.
/// Args: immutable artwork. Returns portable SVG or a named error when text needs outlines.
pub fn export_embedded(doc: &Document) -> Result<String, String> {
    let output = export_embedded_report(doc)?;
    if !output.warnings.is_empty() {
        return Err(format!("SvgReduction: {}", output.warnings.join("; ")));
    }
    Ok(output.svg)
}

/// Keep editable supported text and name every appearance-preserving outline fallback.
/// Args: immutable artwork. Returns portable SVG and explicit reductions.
pub fn export_embedded_report(doc: &Document) -> Result<SvgExport, String> {
    if crate::deep_color::has_native(doc) {
        return Err("SVG cannot preserve native pixel or mask samples".into());
    }
    crate::motion::require_flat_artwork(doc, "SVG")?;
    export_inner_report(doc, false, false, true)
}

pub fn export_frame(doc: &Document, layer: usize, frame_id: u64) -> Result<String, String> {
    export_inner(
        &crate::layout_export::frame_document(doc, layer, frame_id)?,
        false,
        true,
        false,
    )
}

pub fn export_animated(doc: &Document) -> Result<String, String> {
    let report = animated_export(doc)?;
    if !report.warnings.is_empty() {
        return Err(format!("SvgReduction: {}", report.warnings.join("; ")));
    }
    Ok(report.svg)
}

/// Animated SVG plus every effect the file cannot carry.
pub struct SvgExport {
    pub svg: String,
    pub warnings: Vec<String>,
}

/// Build an animated SVG.
///
/// Mapped motion is CSS or SMIL. Move, rotate, scale, width, and height share
/// one transform. Opacity is its own track. Fill reveal and stroke reveal are
/// SMIL. A linear or radial gradient angle is `animateTransform` on
/// `gradientTransform`, added to the designed angle. Stroke width, fill color,
/// dash, gap, and dash offset are not mapped.
///
/// `warnings` names each unmapped effect and its layer or object. That includes
/// Apple glass, turbulence, displacement, color matrix, and a pixel layer that
/// is flattened into the file. A rotating linear or radial gradient is not a warning.
pub fn animated_export(doc: &Document) -> Result<SvgExport, String> {
    if !doc.motion.compositions.is_empty() || doc.motion.scene3d.is_some() {
        return Err("CompositionUnsupported: SVG cannot preserve nested composition timing; use Lottie, motion project or raster animation".into());
    }
    crate::motion::compositions::validate(doc)?;
    for id in doc.motion.shapes() {
        for time in doc.motion.sample_times(id) {
            doc.motion
                .evaluate_frame(time, &mut || true)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(SvgExport {
        svg: export_inner(doc, true, true, false)?,
        warnings: export_warnings(doc),
    })
}

fn animate_tag(
    tag: &str,
    attribute: &str,
    extra: &str,
    motion: &crate::motion::Motion,
    times: &[f32],
    values: &str,
) -> String {
    let duration = motion.duration.max(0.05);
    let keys = times
        .iter()
        .map(|t| format!("{:.7}", (t / duration).clamp(0.0, 1.0)))
        .collect::<Vec<_>>()
        .join(";");
    let repeat = if motion.looped { "indefinite" } else { "1" };
    format!(
        "<{tag} attributeName=\"{attribute}\"{extra} dur=\"{duration:.4}s\" repeatCount=\"{repeat}\" fill=\"freeze\" calcMode=\"linear\" keyTimes=\"{keys}\" values=\"{values}\"/>\n"
    )
}

fn animate_attribute(
    attribute: &str,
    motion: &crate::motion::Motion,
    times: &[f32],
    values: impl Fn(f32) -> f32,
) -> String {
    let values = times
        .iter()
        .map(|t| format!("{:.6}", values(*t)))
        .collect::<Vec<_>>()
        .join(";");
    animate_tag("animate", attribute, "", motion, times, &values)
}

#[derive(Clone, Copy, PartialEq)]
enum SpinTarget {
    Fill,
    Stroke,
}

fn svg_gradient(kind: crate::gradient::GradientKind) -> bool {
    matches!(
        kind,
        crate::gradient::GradientKind::Linear | crate::gradient::GradientKind::Radial
    )
}

fn gradient_turns(motion: &crate::motion::Motion, shape: u64, times: &[f32]) -> bool {
    motion.tracks.iter().any(|track| {
        track.shape == shape
            && track.prop == crate::motion::Prop::GradientAngle
            && !track.keys.is_empty()
    }) || motion
        .expressions
        .iter()
        .any(|e| e.enabled && e.shape == shape && e.prop == crate::motion::Prop::GradientAngle)
        || times.iter().any(|time| {
            motion
                .pose(shape, *time)
                .gradient_angle
                .is_some_and(|angle| angle.abs() > 1e-3)
        })
}

fn paint_gradient(shape: &Shape, target: SpinTarget) -> Option<crate::gradient::Gradient> {
    match target {
        SpinTarget::Fill => (shape.layout.frame || shape.geom.is_closed())
            .then(|| shape.style.fill.gradient())
            .flatten(),
        SpinTarget::Stroke => shape
            .style
            .stroke
            .as_ref()
            .filter(|s| s.width > 0.)?
            .gradient
            .clone(),
    }
}

fn gradient_motion_error(shape: &Shape, target: SpinTarget) -> Option<&'static str> {
    let g = paint_gradient(shape, target)?;
    if !svg_gradient(g.kind) {
        return Some("this gradient kind cannot preserve angle animation");
    }
    if matches!(&shape.geom, Geom::Text(run) if crate::text::has_character_paint(run)) {
        return Some("character paint angle animation is not representable");
    }
    if g.kind == crate::gradient::GradientKind::Radial
        && g.radial_transform(shape.geom.bbox()).invert().is_none()
    {
        return Some("singular affine radial field cannot preserve angle animation");
    }
    if g.kind == crate::gradient::GradientKind::Radial
        && (g.radial_axis.is_some() || g.focal != [0., 0.] || g.inner_radius != 0.)
    {
        let (a, b) = g.endpoints(shape.geom.bbox());
        if (b - a).length() < 1. {
            return Some(
                "sub-unit affine radial field changes native radius during angle animation",
            );
        }
    }
    None
}

/// Rotate the complete native field, then restore its constant affine factors.
/// Args: motion sample times and one fill/stroke. Returns SVG1.1 SMIL or an empty unsupported channel.
fn gradient_motion(
    motion: &crate::motion::Motion,
    shape: &Shape,
    times: &[f32],
    target: SpinTarget,
) -> String {
    let Some(mut gradient) = paint_gradient(shape, target).filter(|g| svg_gradient(g.kind)) else {
        return String::new();
    };
    if !gradient_turns(motion, shape.id, times) || gradient_motion_error(shape, target).is_some() {
        return String::new();
    }
    let bounds = shape.geom.bbox();
    let (a, b) = gradient.endpoints(bounds);
    let center = if gradient.kind == crate::gradient::GradientKind::Linear {
        (a + b) * 0.5
    } else {
        a
    };
    let values = times
        .iter()
        .map(|time| {
            let angle = motion.pose(shape.id, *time).gradient_angle.unwrap_or(0.);
            format!("{angle:.8} {:.8} {:.8}", center.x, center.y)
        })
        .collect::<Vec<_>>()
        .join(";");
    let mut out = animate_tag(
        "animateTransform",
        "gradientTransform",
        " type=\"rotate\"",
        motion,
        times,
        &values,
    );
    if gradient.kind == crate::gradient::GradientKind::Radial
        && (gradient.radial_axis.is_some()
            || gradient.focal != [0., 0.]
            || gradient.inner_radius != 0.)
    {
        gradient.set_angle(gradient.angle(bounds), bounds);
        let m = gradient.radial_transform(bounds);
        let (a, b, c, d) = (m.sx as f64, m.ky as f64, m.kx as f64, m.sy as f64);
        let sx = a.hypot(b);
        let sy = (a * d - b * c) / sx;
        let rotation = b.atan2(a).to_degrees();
        let skew = ((a * c + b * d) / (sx * sx)).atan().to_degrees();
        for (kind, value) in [
            ("translate", format!("{} {}", m.tx, m.ty)),
            ("rotate", rotation.to_string()),
            ("scale", format!("{sx} {sy}")),
            ("skewX", skew.to_string()),
        ] {
            out.push_str(&animate_tag(
                "animateTransform",
                "gradientTransform",
                &format!(" type=\"{kind}\" additive=\"sum\""),
                motion,
                &[0., motion.duration.max(0.05)],
                &format!("{value};{value}"),
            ));
        }
    }
    out
}

fn insert_gradient_motion(defs: &mut String, start: usize, motion: &str, gradient_id: usize) {
    if motion.is_empty() || start > defs.len() {
        return;
    }
    let region = &defs[start..];
    let Some(id) = region.find(&format!("id=\"g{gradient_id}\"")) else {
        return;
    };
    let suffix = &region[id..];
    if let Some(at) = suffix
        .find("</linearGradient>")
        .into_iter()
        .chain(suffix.find("</radialGradient>"))
        .min()
    {
        defs.insert_str(start + id + at, motion);
    }
}

fn svg_fx(fx: &crate::filter::Fx) -> bool {
    !matches!(
        fx,
        crate::filter::Fx::AppleGlass { .. }
            | crate::filter::Fx::Turbulence { .. }
            | crate::filter::Fx::Displacement { .. }
            | crate::filter::Fx::ColorMatrix { .. }
    )
}

fn motion_exported(shape: &Shape, prop: crate::motion::Prop) -> bool {
    use crate::motion::Prop;
    match prop {
        Prop::X
        | Prop::Y
        | Prop::Rotation
        | Prop::Scale
        | Prop::Width
        | Prop::Height
        | Prop::Opacity => true,
        Prop::FillReveal => {
            !shape.layout.frame && !shape.style.fill.is_none() && shape.geom.is_closed()
        }
        Prop::StrokeReveal => {
            !shape.layout.frame
                && shape
                    .style
                    .stroke
                    .as_ref()
                    .is_some_and(|stroke| stroke.width > 0.0)
        }
        Prop::GradientAngle => {
            [SpinTarget::Fill, SpinTarget::Stroke]
                .into_iter()
                .any(|target| paint_gradient(shape, target).is_some())
                && [SpinTarget::Fill, SpinTarget::Stroke]
                    .into_iter()
                    .all(|target| gradient_motion_error(shape, target).is_none())
        }
        Prop::StrokeWidth | Prop::Fill | Prop::Dash | Prop::Gap | Prop::DashLength => false,
    }
}

fn export_warnings(doc: &Document) -> Vec<String> {
    let mut warnings = Vec::new();
    for layer in &doc.layers {
        if let Some(graph) = &layer.svg_filter {
            warnings.extend(graph.reductions.iter().cloned());
        }
        if layer.filters.active() {
            warnings.extend(
                crate::filter::export_notes(&layer.filters)
                    .into_iter()
                    .map(|note| format!("{}: {note}", layer.name)),
            );
            for fx in &layer.filters.items {
                if !svg_fx(fx) {
                    warnings.push(format!(
                        "{} on layer \"{}\" is not representable in SVG",
                        fx.name(),
                        layer.name
                    ));
                }
            }
        }
        match &layer.kind {
            LayerKind::Raster { pixels, .. } => {
                if !pixels.is_invisible() && !crate::compositor::is_paper_raster(layer) {
                    warnings.push(format!(
                        "Pixel layer \"{}\" is flattened into the SVG",
                        layer.name
                    ));
                }
            }
            LayerKind::Vector { shapes } => {
                for shape in shapes {
                    if shape.guide {
                        continue;
                    }
                    if shape.filters.active() {
                        warnings.extend(
                            crate::filter::export_notes(&shape.filters)
                                .into_iter()
                                .map(|note| format!("{}: {note}", shape.name)),
                        );
                        for fx in &shape.filters.items {
                            if !svg_fx(fx) {
                                warnings.push(format!(
                                    "{} on \"{}\" in layer \"{}\" is not representable in SVG",
                                    fx.name(),
                                    shape.name,
                                    layer.name
                                ));
                            }
                        }
                    }
                    let props: std::collections::HashSet<_> = doc
                        .motion
                        .tracks
                        .iter()
                        .filter(|t| t.shape == shape.id && !t.keys.is_empty())
                        .map(|t| t.prop)
                        .chain(
                            doc.motion
                                .expressions
                                .iter()
                                .filter(|e| e.enabled && e.shape == shape.id)
                                .map(|e| e.prop),
                        )
                        .collect();
                    for prop in props {
                        if !motion_exported(shape, prop) {
                            let reason = if prop == crate::motion::Prop::GradientAngle {
                                [SpinTarget::Fill, SpinTarget::Stroke]
                                    .into_iter()
                                    .find_map(|target| gradient_motion_error(shape, target))
                                    .unwrap_or("no representable gradient angle channel")
                            } else {
                                "channel is not representable"
                            };
                            warnings.push(format!(
                                "SvgReduction: {} on \"{}\" in layer \"{}\": {reason}",
                                prop.name(),
                                shape.name,
                                layer.name
                            ));
                        }
                    }
                }
            }
        }
    }
    warnings
}

fn write_animated_shape(
    body: &mut String,
    defs: &mut String,
    grad_id: &mut usize,
    shape: &Shape,
    motion: &crate::motion::Motion,
) {
    use crate::motion::Prop;
    let times = motion.sample_times(shape.id);
    let bounds = shape.world_bbox();
    let center = bounds.center();

    body.push_str(&format!(
        "<g class=\"oma-a\" style=\"animation-name: oma-{}; transform-origin: {:.4}px {:.4}px\">\n",
        shape.id, center.x, center.y
    ));
    let mut component = shape.clone();
    component.opacity = 1.0;
    if !shape.style.fill.is_none() && shape.geom.is_closed() {
        component.style.stroke = None;
        body.push_str(&format!(
            "<g class=\"oma-a\" style=\"animation-name: oma-{}-opacity\">\n",
            shape.id
        ));
        let reveal = motion.value(shape.id, Prop::FillReveal, 0.0).is_some();
        if reveal {
            let id = format!("oma-fill-reveal-{}", shape.id);
            let initial = motion
                .pose(shape.id, 0.0)
                .fill_reveal
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            defs.push_str(&format!("<clipPath id=\"{id}\" clipPathUnits=\"userSpaceOnUse\"><rect x=\"{:.4}\" y=\"{:.4}\" width=\"{:.4}\" height=\"{:.4}\">\n",bounds.min.x,bounds.max.y-bounds.height()*initial,bounds.width(),bounds.height()*initial));
            defs.push_str(&animate_attribute("y", motion, &times, |time| {
                bounds.max.y
                    - bounds.height()
                        * motion
                            .pose(shape.id, time)
                            .fill_reveal
                            .unwrap_or(1.0)
                            .clamp(0.0, 1.0)
            }));
            defs.push_str(&animate_attribute("height", motion, &times, |time| {
                bounds.height()
                    * motion
                        .pose(shape.id, time)
                        .fill_reveal
                        .unwrap_or(1.0)
                        .clamp(0.0, 1.0)
            }));
            defs.push_str("</rect></clipPath>\n");
            body.push_str(&format!("<g clip-path=\"url(#{id})\">\n"));
        }
        let defs_at = defs.len();
        let mut part = String::new();
        write_shape(
            &mut part,
            defs,
            grad_id,
            &component,
            &xf_attr(&component),
            true,
            None,
        );
        let spin = gradient_motion(motion, &component, &times, SpinTarget::Fill);
        insert_gradient_motion(defs, defs_at, &spin, *grad_id);
        body.push_str(&part.replacen(
            &format!("id=\"oma-{}\"", shape.id),
            &format!("id=\"oma-{}-fill\"", shape.id),
            1,
        ));
        if reveal {
            body.push_str("</g>\n");
        }
        body.push_str("</g>\n");
    }
    if let Some(stroke) = shape
        .style
        .stroke
        .as_ref()
        .filter(|stroke| stroke.width > 0.0)
    {
        body.push_str(&format!(
            "<g class=\"oma-a\" style=\"animation-name: oma-{}-opacity\">\n",
            shape.id
        ));
        component.style.fill = Fill::None;
        component.style.stroke = Some(stroke.clone());
        let reveal = motion.value(shape.id, Prop::StrokeReveal, 0.0).is_some();
        if reveal {
            let id = format!("oma-stroke-reveal-{}", shape.id);
            let mask_bounds = bounds.inflate(stroke.width * 2.0 + 2.0);
            defs.push_str(&format!("<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" mask-type=\"alpha\" x=\"{:.4}\" y=\"{:.4}\" width=\"{:.4}\" height=\"{:.4}\">\n",mask_bounds.min.x,mask_bounds.min.y,mask_bounds.width(),mask_bounds.height()));
            let contours = shape.world_contours(128);
            // `is_closed` is true when any compound contour is closed. The
            // reveal mask has to follow each contour, matching path_data.
            let closed_at = |index: usize| {
                if let Geom::Paths { paths, .. } = &shape.geom {
                    paths
                        .iter()
                        .filter(|path| path.anchors.len() >= 2)
                        .nth(index)
                        .is_some_and(|path| path.closed)
                } else {
                    shape.geom.is_closed()
                }
            };
            let lengths: Vec<f32> = contours
                .iter()
                .enumerate()
                .map(|(index, points)| {
                    let closed = closed_at(index);
                    points
                        .windows(2)
                        .map(|pair| (pair[1] - pair[0]).length())
                        .sum::<f32>()
                        + if closed && points.len() > 1 {
                            (points[0] - points[points.len() - 1]).length()
                        } else {
                            0.0
                        }
                })
                .collect();
            let total: f32 = lengths.iter().sum();
            let mut passed = 0.0;
            // Add a near-zero sample so a round start cap is absent at zero,
            // but appears as soon as this contour begins drawing.
            for (index, (points, length)) in contours.iter().zip(lengths).enumerate() {
                let closed = closed_at(index);
                if length <= 1e-5 {
                    continue;
                }
                let offset = |time| {
                    length
                        - (total
                            * motion
                                .pose(shape.id, time)
                                .stroke_reveal
                                .unwrap_or(1.0)
                                .clamp(0.0, 1.0)
                            - passed)
                            .clamp(0.0, length)
                };
                defs.push_str(&format!("<path d=\"{}\" fill=\"none\" stroke=\"white\" stroke-width=\"{:.4}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\" stroke-dasharray=\"{length:.5} {length:.5}\" stroke-dashoffset=\"{:.5}\">\n",poly_d(points,closed),stroke.width+0.5,stroke.cap.name().to_ascii_lowercase(),stroke.join.name().to_ascii_lowercase(),offset(0.0)));
                defs.push_str(&animate_attribute(
                    "stroke-dashoffset",
                    motion,
                    &times,
                    offset,
                ));
                let mut cap_times = times.clone();
                for pair in times.windows(2) {
                    cap_times.push(pair[0] + (pair[1] - pair[0]) * 0.0001);
                }
                cap_times.sort_by(f32::total_cmp);
                defs.push_str(&animate_attribute("opacity", motion, &cap_times, |time| {
                    if total * motion.pose(shape.id, time).stroke_reveal.unwrap_or(1.0) > passed {
                        1.0
                    } else {
                        0.0
                    }
                }));
                defs.push_str("</path>\n");
                passed += length;
            }
            defs.push_str("</mask>\n");
            body.push_str(&format!("<g mask=\"url(#{id})\">\n"));
        }
        let defs_at = defs.len();
        let mut part = String::new();
        write_shape(
            &mut part,
            defs,
            grad_id,
            &component,
            &xf_attr(&component),
            true,
            None,
        );
        let spin = gradient_motion(motion, &component, &times, SpinTarget::Stroke);
        insert_gradient_motion(defs, defs_at, &spin, *grad_id);
        body.push_str(&part.replacen(
            &format!("id=\"oma-{}\"", shape.id),
            &format!("id=\"oma-{}-stroke\"", shape.id),
            1,
        ));
        if reveal {
            body.push_str("</g>\n");
        }
        body.push_str("</g>\n");
    }
    body.push_str("</g>\n");
}

/// A self-contained vector node for faithful non-rectangular HTML artwork.
pub(crate) fn shape_fragment(shape: &Shape) -> String {
    let bounds = shape.world_bbox();
    let mut body = String::new();
    let mut defs = String::new();
    write_shape(
        &mut body,
        &mut defs,
        &mut (shape.id as usize),
        shape,
        &xf_attr(shape),
        true,
        None,
    );
    body = body.replace(
        &format!("id=\"oma-{}\"", shape.id),
        &format!("id=\"oma-vector-{}\"", shape.id),
    );
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" viewBox=\"{} {} {} {}\" width=\"100%\" height=\"100%\" preserveAspectRatio=\"none\" aria-hidden=\"true\"><defs>{defs}</defs>{body}</svg>",
        bounds.min.x,
        bounds.min.y,
        bounds.width().max(1.0),
        bounds.height().max(1.0)
    )
}

fn artwork_mask_wrap(
    defs: &mut String,
    doc: &Document,
    masks: &[crate::artwork_mask::ArtworkMask],
    content: String,
    key: &str,
    parent: tiny_skia::Transform,
) -> String {
    let mut content = content;
    for (index, mask) in masks.iter().enumerate() {
        let id = format!("oma-live-mask-{key}-{index}");
        let source = mask.source.shape.map_or_else(
            || format!("oma-source-layer-{}", mask.source.layer),
            |id| format!("oma-source-shape-{id}"),
        );
        let t = parent
            .invert()
            .unwrap_or_default()
            .pre_concat(mask.placement());
        let local = mask.region.unwrap_or_else(|| {
            doc.layers
                .iter()
                .filter_map(layer_bounds)
                .fold(
                    Bounds::from_min_size(Pt::ZERO, Pt::new(doc.width, doc.height)),
                    |a, b| a.union(b),
                )
                .inflate(2.)
        });
        let mut points = [
            tiny_skia::Point::from_xy(local.min.x, local.min.y),
            tiny_skia::Point::from_xy(local.max.x, local.min.y),
            tiny_skia::Point::from_xy(local.max.x, local.max.y),
            tiny_skia::Point::from_xy(local.min.x, local.max.y),
        ];
        t.pre_concat(if mask.region.is_some() {
            mask.region_placement()
        } else {
            tiny_skia::Transform::identity()
        })
        .map_points(&mut points);
        let min_x = points.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let min_y = points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let max_x = points.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        let max_y = points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        let min_x = min_x - 2.;
        let min_y = min_y - 2.;
        let max_x = max_x + 2.;
        let max_y = max_y + 2.;
        let kind = if mask.mode == crate::artwork_mask::MaskMode::Luminance {
            "luminance"
        } else {
            "alpha"
        };
        let mut source_content = format!("<use href=\"#{source}\"/>");
        if let Some(region) = mask.region {
            let clip = format!("{id}-region");
            let r = mask.region_placement();
            defs.push_str(&format!("<clipPath id=\"{clip}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" transform=\"matrix({} {} {} {} {} {})\"/></clipPath>",region.min.x,region.min.y,region.width(),region.height(),r.sx,r.ky,r.kx,r.sy,r.tx,r.ty));
            source_content = format!("<g clip-path=\"url(#{clip})\">{source_content}</g>");
        }
        defs.push_str(&format!("<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" mask-type=\"{}\" color-interpolation=\"sRGB\" x=\"{min_x}\" y=\"{min_y}\" width=\"{}\" height=\"{}\"><g transform=\"matrix({} {} {} {} {} {})\">{source_content}</g></mask>",kind,(max_x-min_x).max(0.001),(max_y-min_y).max(0.001),t.sx,t.ky,t.kx,t.sy,t.tx,t.ty));
        content = format!("<g mask=\"url(#{id})\">{content}</g>");
    }
    content
}

struct SvgTreeEmit<'a> {
    doc: &'a Document,
    layer_index: usize,
    body: &'a mut String,
    defs: &'a mut String,
    grad_id: &'a mut usize,
    css: &'a mut String,
    motion: &'a crate::motion::Motion,
    animate: bool,
    text_as_paths: bool,
    embedded: Option<&'a crate::text::svg_fonts::Embedded>,
}

fn write_shape_tree(shapes: &[Shape], emit: &mut SvgTreeEmit<'_>) {
    let frames: std::collections::HashSet<_> = shapes
        .iter()
        .filter(|s| s.layout.frame)
        .map(|s| s.id)
        .collect();
    let mut children: std::collections::HashMap<Option<u64>, Vec<&Shape>> =
        std::collections::HashMap::new();
    for shape in shapes {
        children
            .entry(shape.layout.parent.filter(|id| frames.contains(id)))
            .or_default()
            .push(shape);
    }
    fn visit(
        parent: Option<u64>,
        children: &std::collections::HashMap<Option<u64>, Vec<&Shape>>,
        emit: &mut SvgTreeEmit<'_>,
        depth: usize,
    ) {
        if depth >= 64 {
            return;
        }
        for shape in children.get(&parent).into_iter().flatten() {
            if shape.guide {
                continue;
            }
            let original = *shape;
            let independent = shape.filters.independent() || shape.fill_opacity < 1.;
            let normalized;
            let shape = if independent {
                let mut s = (*original).clone();
                s.filters = Default::default();
                s.opacity = 1.;
                s.fill_opacity = 1.;
                s.blend = crate::color::Blend::Normal;
                s.blend_interior = false;
                normalized = s;
                &normalized
            } else {
                original
            };
            let appearance_start = emit.body.len();
            let mut extra = String::new();
            if shape.filters.active() {
                let fid = format!("oma-fx-s{}", shape.id);
                let r = shape
                    .world_bbox()
                    .inflate(crate::filter::svg_pad(&shape.filters));
                if let Some(filter) = crate::filter::svg_filter(
                    &fid,
                    &shape.filters,
                    [r.min.x, r.min.y, r.width().max(1.0), r.height().max(1.0)],
                ) {
                    emit.defs.push_str(&filter);
                    extra.push_str(&format!(" filter=\"url(#{fid})\""));
                }
            }
            if shape.layout.frame {
                let animated = emit
                    .animate
                    .then(|| {
                        emit.motion
                            .css_keyframes(shape.id, &format!("oma-{}", shape.id), shape.opacity)
                    })
                    .flatten();
                if let Some(keyframes) = &animated {
                    emit.css.push_str(keyframes);
                    let center = shape.world_bbox().center();
                    emit.body.push_str(&format!("<g class=\"oma-a\" style=\"animation-name:oma-{},oma-{}-opacity;transform-origin:{:.4}px {:.4}px\">\n",shape.id,shape.id,center.x,center.y));
                }
                emit.body.push_str(&format!(
                    "<g id=\"oma-frame-{}\" style=\"mix-blend-mode:{};isolation:isolate\" opacity=\"{:.3}\"{}{}{extra}>\n",
                    shape.id,
                    shape.blend.css(),
                    if animated.is_some() {
                        1.0
                    } else {
                        shape.opacity
                    },
                    if shape.visible {
                        ""
                    } else {
                        " visibility=\"hidden\""
                    },
                    xf_attr(shape)
                ));
                let mut background = (*shape).clone();
                background.rotation = 0.0;
                background.opacity = 1.0;
                background.blend = crate::color::Blend::Normal;
                background.mask = None;
                let object_mask = object_mask_definition(emit.defs, shape);
                if let Some(id) = &object_mask {
                    emit.body.push_str(&format!("<g mask=\"url(#{id})\">"));
                }
                let defs_at = emit.defs.len();
                write_shape(
                    emit.body,
                    emit.defs,
                    emit.grad_id,
                    &background,
                    "",
                    false,
                    emit.embedded,
                );
                if emit.animate {
                    let times = emit.motion.sample_times(shape.id);
                    let stroke_has_gradient = shape
                        .style
                        .stroke
                        .as_ref()
                        .is_some_and(|s| s.width > 0. && s.gradient.is_some());
                    let fill_id = *emit.grad_id - usize::from(stroke_has_gradient);
                    let spin = gradient_motion(emit.motion, shape, &times, SpinTarget::Fill);
                    insert_gradient_motion(emit.defs, defs_at, &spin, fill_id);
                    let spin = gradient_motion(emit.motion, shape, &times, SpinTarget::Stroke);
                    insert_gradient_motion(emit.defs, defs_at, &spin, *emit.grad_id);
                }
                if shape.layout.clip {
                    let clip_id = format!("oma-frame-clip-{}", shape.id);
                    emit.defs.push_str(&format!("<clipPath id=\"{clip_id}\" clipPathUnits=\"userSpaceOnUse\"><path d=\"{}\"/></clipPath>\n",path_data(&background)));
                    emit.body.push_str(&format!("<g clip-path=\"url(#{clip_id})\">\n"));
                }
                visit(Some(shape.id), children, emit, depth + 1);
                if shape.layout.clip {
                    emit.body.push_str("</g>\n");
                }
                if object_mask.is_some() {
                    emit.body.push_str("</g>\n");
                }
                emit.body.push_str("</g>\n");
                if animated.is_some() {
                    emit.body.push_str("</g>\n");
                }
            } else if let Some(keyframes) = emit
                .animate
                .then(|| {
                    emit.motion
                        .css_keyframes(shape.id, &format!("oma-{}", shape.id), shape.opacity)
                })
                .flatten()
            {
                emit.css.push_str(&keyframes);
                emit.body.push_str(&format!("<g{extra}>\n"));
                write_animated_shape(emit.body, emit.defs, emit.grad_id, shape, emit.motion);
                emit.body.push_str("</g>\n");
            } else {
                extra.push_str(&xf_attr(shape));
                write_shape(
                    emit.body,
                    emit.defs,
                    emit.grad_id,
                    shape,
                    &extra,
                    emit.text_as_paths,
                    emit.embedded,
                );
            }
            if independent {
                let content = emit.body.split_off(appearance_start);
                emit.body.push_str(&appearance::wrap(
                    emit.defs,
                    &format!("oma-fx-s{}", original.id),
                    &content,
                    original.world_bbox(),
                    &original.filters,
                    appearance::WrapStyle {
                        blend: original.blend,
                        opacity: original.opacity,
                        fill: original.fill_opacity,
                        interior: original.blend_interior,
                    },
                ));
            }
            if !original.artwork_masks.is_empty() {
                let content = emit.body.split_off(appearance_start);
                emit.body.push_str(&artwork_mask_wrap(
                    emit.defs,
                    emit.doc,
                    &original.artwork_masks,
                    content,
                    &format!("s{}", original.id),
                    crate::compositor::shape_parent_transform(
                        emit.doc,
                        emit.layer_index,
                        original.id,
                    ),
                ));
            }
            if emit
                .doc
                .mask_sources()
                .iter()
                .any(|source| source.shape == Some(original.id))
            {
                let content = emit.body.split_off(appearance_start);
                let t = crate::compositor::shape_parent_transform(
                    emit.doc,
                    emit.layer_index,
                    original.id,
                );
                emit.defs.push_str(&format!("<g id=\"oma-source-shape-{}\" transform=\"matrix({} {} {} {} {} {})\">{content}</g>",original.id,t.sx,t.ky,t.kx,t.sy,t.tx,t.ty));
            }
        }
    }
    visit(None, &children, emit, 0);
}

/// Export current pose overrides for source filter evaluation.
/// Args: editable document and evaluated object poses. Returns vector SVG at this frame.
pub(crate) fn export_posed(
    doc: &Document,
    poses: &std::collections::HashMap<u64, crate::motion::Pose>,
) -> Result<String, String> {
    let source = export_inner(doc, false, true, false)?;
    let xml = roxmltree::Document::parse(&source).map_err(|e| e.to_string())?;
    let mut edits = Vec::new();
    for node in xml.descendants().filter(|n| n.is_element()) {
        let Some(id) = node
            .attribute("id")
            .and_then(|id| id.strip_prefix("oma-"))
            .and_then(|id| id.parse::<u64>().ok())
        else {
            continue;
        };
        let Some(pose) = poses.get(&id) else {
            continue;
        };
        let Some(shape) = doc.layers.iter().find_map(|l| l.find(id)) else {
            continue;
        };
        let transform = pose.to_skia(shape.world_bbox().center());
        edits.push((
            node.range().start,
            format!("<g transform=\"{}\">", crate::svg_source::matrix(transform)),
        ));
        edits.push((node.range().end, "</g>".to_string()));
    }
    edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut output = source;
    for (at, text) in edits {
        output.insert_str(at, &text);
    }
    Ok(output)
}

fn export_inner(
    doc: &Document,
    animate: bool,
    text_as_paths: bool,
    embed_fonts: bool,
) -> Result<String, String> {
    Ok(export_inner_report(doc, animate, text_as_paths, embed_fonts)?.svg)
}

fn export_inner_report(
    doc: &Document,
    animate: bool,
    text_as_paths: bool,
    embed_fonts: bool,
) -> Result<SvgExport, String> {
    doc.validate_hierarchy()?;
    doc.require_no_layer_clipping("SVG")?;
    let mut prepared;
    let doc = if embed_fonts {
        prepared = doc.clone();
        crate::text_geometry::reflow(&mut prepared);
        &prepared
    } else {
        doc
    };
    let embedded = embed_fonts
        .then(|| crate::text::svg_fonts::Embedded::new(doc))
        .transpose()?;
    let mut body = String::new();
    let mut layer_outputs = std::collections::HashMap::<u64, String>::new();
    let mut defs = String::new();
    let mut grad_id = 0usize;
    let mut css = embedded
        .as_ref()
        .map_or_else(String::new, |fonts| fonts.css.clone());
    let motion = &doc.motion;
    let looping = if motion.looped { "infinite" } else { "1" };
    if animate && !motion.is_empty() {
        css.push_str(&format!(
            ".oma-a {{ animation-duration: {:.3}s; animation-iteration-count: {looping}; animation-fill-mode: both; animation-timing-function: linear; transform-box: view-box; }}\n",
            motion.duration.max(0.05)
        ));
    }

    // Serialize descendants before parents, independent of their flat storage order.
    let by_id: std::collections::HashMap<_, _> = doc.layers.iter().map(|l| (l.id, l)).collect();
    let mut children = std::collections::HashMap::<u64, Vec<&Layer>>::new();
    for layer in &doc.layers {
        if let Some(parent) = layer.parent {
            children.entry(parent).or_default().push(layer);
        }
    }
    let mut order: Vec<_> = doc.layers.iter().collect();
    order.sort_by_cached_key(|layer| {
        let mut depth = 0;
        let mut parent = layer.parent;
        while let Some(id) = parent {
            depth += 1;
            parent = by_id[&id].parent;
        }
        std::cmp::Reverse(depth)
    });
    for layer in order {
        let raster_animation = if animate && layer.kind.pixels().is_some() {
            motion.css_keyframes(layer.id, &format!("oma-{}", layer.id), layer.opacity)
        } else {
            None
        };
        if let Some(keyframes) = &raster_animation {
            css.push_str(keyframes);
        }
        let opacity = if raster_animation.is_some() {
            1.0
        } else {
            layer.opacity
        };
        let wrap_motion = |output: String| {
            if raster_animation.is_some() {
                let center = layer.kind.raster_bounds().unwrap().center();
                format!(
                    "<g class=\"oma-a\" style=\"animation-name: oma-{}; transform-origin: {:.4}px {:.4}px\"><g class=\"oma-a\" style=\"animation-name: oma-{}-opacity\">{output}</g></g>",
                    layer.id, center.x, center.y, layer.id
                )
            } else {
                output
            }
        };
        let fx_id = format!("oma-fx-{}", layer.id);
        let independent = layer.filters.independent() || layer.fill_opacity < 1.;
        let fx_attr = if layer.filters.active() && !independent {
            let b = layer_bounds(layer).unwrap_or(crate::geom::Bounds {
                min: crate::geom::Pt::ZERO,
                max: crate::geom::Pt::new(doc.width, doc.height),
            });
            let pad = crate::filter::svg_pad(&layer.filters);
            let r = b.inflate(pad);
            if let Some(f) = crate::filter::svg_filter(
                &fx_id,
                &layer.filters,
                [r.min.x, r.min.y, r.width().max(1.0), r.height().max(1.0)],
            ) {
                defs.push_str(&f);
                format!(" filter=\"url(#{fx_id})\"")
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let mut layer_body = String::new();
        if layer.is_group {
            for child in children.get(&layer.id).into_iter().flatten() {
                if doc
                    .mask_sources()
                    .contains(&crate::artwork_mask::MaskSource {
                        layer: child.id,
                        shape: None,
                    })
                {
                    continue;
                }
                if let Some(output) = layer_outputs.get(&child.id) {
                    layer_body.push_str(output);
                }
            }
        }
        match &layer.kind {
            LayerKind::Vector { shapes } => {
                write_shape_tree(
                    shapes,
                    &mut SvgTreeEmit {
                        doc,
                        layer_index: doc.layers.iter().position(|l| l.id == layer.id).unwrap(),
                        body: &mut layer_body,
                        defs: &mut defs,
                        grad_id: &mut grad_id,
                        css: &mut css,
                        motion,
                        animate,
                        text_as_paths,
                        embedded: embedded.as_ref(),
                    },
                );
            }
            LayerKind::Raster { pixels, .. } => {
                if !pixels.is_invisible() && !crate::compositor::is_paper_raster(layer) {
                    let image =
                        pixel_image(pixels, crate::compositor::layer_pixel_transform(layer))?;
                    if animate
                        && motion
                            .value(layer.id, crate::motion::Prop::FillReveal, 0.0)
                            .is_some()
                    {
                        let clip_id = format!("oma-raster-reveal-{}", layer.id);
                        let times = motion.sample_times(layer.id);
                        let reveal = |time| {
                            motion
                                .pose(layer.id, time)
                                .fill_reveal
                                .unwrap_or(1.0)
                                .clamp(0.0, 1.0)
                        };
                        let xf = crate::compositor::layer_pixel_transform(layer);
                        defs.push_str(&format!("<clipPath id=\"{clip_id}\" clipPathUnits=\"userSpaceOnUse\"><rect x=\"0\" y=\"{}\" width=\"{}\" height=\"{}\" transform=\"matrix({} {} {} {} {} {})\">", pixels.h as f32 * (1.0 - reveal(0.0)), pixels.w, pixels.h as f32 * reveal(0.0), xf.sx, xf.ky, xf.kx, xf.sy, xf.tx, xf.ty));
                        defs.push_str(&animate_attribute("y", motion, &times, |time| {
                            pixels.h as f32 * (1.0 - reveal(time))
                        }));
                        defs.push_str(&animate_attribute("height", motion, &times, |time| {
                            pixels.h as f32 * reveal(time)
                        }));
                        defs.push_str("</rect></clipPath>");
                        layer_body
                            .push_str(&format!("<g clip-path=\"url(#{clip_id})\">{image}</g>"));
                    } else {
                        layer_body.push_str(&image);
                    }
                }
            }
        }
        if layer_body.is_empty() && !layer.is_group {
            continue;
        }
        if let Some(graph) = &layer.svg_filter {
            layer_body = graph.wrap(&mut defs, &format!("oma-graph-{}-", layer.id), layer_body);
        }
        if independent {
            if let Some(mask_id) = write_layer_mask(&mut defs, layer)? {
                layer_body = format!("<g mask=\"url(#{mask_id})\">{layer_body}</g>");
            }
            let bounds = layer_bounds(layer).unwrap_or(Bounds::from_min_size(
                Pt::ZERO,
                Pt::new(doc.width, doc.height),
            ));
            let composed = appearance::wrap(
                &mut defs,
                &format!("oma-fx-l{}", layer.id),
                &layer_body,
                bounds,
                &layer.filters,
                appearance::WrapStyle {
                    blend: layer.blend,
                    opacity,
                    fill: layer.fill_opacity,
                    interior: layer.blend_interior,
                },
            );
            layer_outputs.insert(
                layer.id,
                wrap_motion(format!(
                    "<g inkscape:label=\"{}\"{}>{}</g>",
                    xml_escape(&layer.name),
                    if layer.visible {
                        ""
                    } else {
                        " visibility=\"hidden\""
                    },
                    artwork_mask_wrap(
                        &mut defs,
                        doc,
                        &layer.artwork_masks,
                        composed,
                        &format!("l{}", layer.id),
                        tiny_skia::Transform::identity()
                    )
                )),
            );
            continue;
        }
        let mut output = String::new();
        output.push_str(&format!(
            "<g id=\"oma-layer-{}\" inkscape:label=\"{}\"{} opacity=\"{:.3}\" style=\"mix-blend-mode:{};isolation:{}\"{fx_attr}>\n",
            layer.id, xml_escape(&layer.name), if layer.visible { "" } else { " visibility=\"hidden\"" },
            opacity,
            layer.blend.css(),
            if layer.is_group && layer.pass_through { "auto" } else { "isolate" }
        ));
        // Canvas masks the layer before applying its effects. Keep the mask on
        // an inner group so SVG's filter-before-mask order cannot reverse that.
        if let Some(mask_id) = write_layer_mask(&mut defs, layer)? {
            output.push_str(&format!("<g mask=\"url(#{mask_id})\">\n{layer_body}</g>\n"));
        } else {
            output.push_str(&layer_body);
        }
        output.push_str("</g>\n");
        let output = artwork_mask_wrap(
            &mut defs,
            doc,
            &layer.artwork_masks,
            output,
            &format!("l{}", layer.id),
            tiny_skia::Transform::identity(),
        );
        layer_outputs.insert(layer.id, wrap_motion(output));
    }

    let sources = doc.mask_sources();
    for layer in &doc.layers {
        if sources.contains(&crate::artwork_mask::MaskSource {
            layer: layer.id,
            shape: None,
        })
            && let Some(output) = layer_outputs.get(&layer.id) {
                defs.push_str(&format!(
                    "<g id=\"oma-source-layer-{}\">{output}</g>",
                    layer.id
                ));
            }
    }
    for layer in doc.layers.iter().filter(|layer| {
        layer.parent.is_none()
            && !sources.contains(&crate::artwork_mask::MaskSource {
                layer: layer.id,
                shape: None,
            })
    }) {
        if let Some(output) = layer_outputs.get(&layer.id) {
            body.push_str(output);
        }
    }

    let style = if css.is_empty() {
        String::new()
    } else {
        format!("<style>\n{css}</style>\n")
    };
    Ok(SvgExport {
        warnings: embedded
            .as_ref()
            .map_or_else(Vec::new, |fonts| fonts.warnings.clone()),
        svg: format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" text-rendering=\"geometricPrecision\">\n{style}<defs>\n{defs}</defs>\n{body}</svg>\n",
            doc.width, doc.height, doc.width, doc.height
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Cmd, Shape, Style, apply};
    use crate::geom::{Geom, Pt};

    #[test]
    fn svg_type_paint_keeps_one_outer_affine_and_nested_pattern_coordinates() {
        use crate::gradient::{Gradient, GradientKind};
        let bounds = Bounds::from_min_size(Pt::new(10., 20.), Pt::new(80., 40.));
        let inverse = tiny_skia::Transform::from_row(2., 0., 0., 3., -4., 7.);
        let mut gradient = Gradient::new(GradientKind::Radial, Rgba::BLACK, Rgba::WHITE);
        gradient.from = [0., 0.];
        gradient.to = [0.5, 0.];
        gradient.radial_axis = Some([0.2, 0.8]);
        gradient.focal = [0.1, 0.2];
        gradient.inner_radius = 0.15;
        let definitions = type_paint_definition(
            &Fill::Gradient(gradient),
            bounds,
            "range-gradient",
            inverse,
            &[],
        );
        let wrapped = format!("<svg>{definitions}</svg>");
        let xml = roxmltree::Document::parse(&wrapped).unwrap();
        let root = xml
            .descendants()
            .find(|n| n.attribute("id") == Some("range-gradient"))
            .unwrap();
        assert_eq!(
            root.attribute("gradientTransform"),
            Some("matrix(2 0 0 3 -4 7) matrix(40 0 16 32 10 20)")
        );
        assert_eq!(root.attribute("fx"), Some("0.1"));
        assert_eq!(root.attribute("fy"), Some("0.2"));
        assert_eq!(root.attribute("fr"), Some("0.15"));

        let pattern = Fill::Pattern(crate::svg_source::SvgPattern {
            definitions: r##"<pattern id="tile" patternUnits="userSpaceOnUse" width="8" height="8" patternTransform="translate(1 0)"><rect width="4" height="8" fill="#f00"/></pattern>"##.into(),
            id: "tile".into(),
            transform: [1., 0., 0., 1., 0., 0.],
            opacity: 0.4,
        });
        let definitions = type_paint_definition(&pattern, bounds, "range-pattern", inverse, &[]);
        let wrapped = format!("<svg>{definitions}</svg>");
        let xml = roxmltree::Document::parse(&wrapped).unwrap();
        let root = xml
            .descendants()
            .find(|n| n.attribute("id") == Some("range-pattern"))
            .unwrap();
        assert_eq!(
            root.attribute("patternTransform"),
            Some("matrix(2 0 0 3 -4 7) matrix(80 0 0 40 10 20)")
        );
        let resource = root.attribute("href").unwrap().strip_prefix('#').unwrap();
        let tile = xml
            .descendants()
            .find(|n| n.attribute("id") == Some(resource))
            .unwrap();
        assert_eq!(tile.attribute("patternTransform"), Some("translate(1 0)"));
        assert_eq!(paint_opacity(&pattern), 0.4);
    }

    #[test]
    fn svg_type_source_character_patterns_keep_opacity_through_native_and_export() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="140" height="80"><text x="12" y="54" font-family="Liberation Sans" font-size="40">MM</text></svg>"#;
        let (mut doc, _) = crate::formats::svg::read(source, "Pattern range").unwrap();
        doc.transparent = true;
        let shape = doc
            .layers
            .iter_mut()
            .filter_map(|l| l.kind.shapes_mut())
            .flatten()
            .find(|s| matches!(s.geom, Geom::Text(_)))
            .unwrap();
        let Geom::Text(run) = &mut shape.geom else {
            unreachable!()
        };
        run.set_character_style(0, 2, |span| span.fill = Some(Fill::Pattern(crate::svg_source::SvgPattern {
            definitions: r##"<pattern id="tile" patternUnits="userSpaceOnUse" width="1" height="1"><rect width="1" height="1" fill="#ff0000"/></pattern>"##.into(),
            id: "tile".into(),
            transform: [1., 0., 0., 1., 0., 0.],
            opacity: 0.4,
        })));
        crate::text::fill_contours(&mut shape.geom);
        let native = crate::compositor::render_export(&doc, 1).unwrap();
        let maximum_alpha = native.pixels().iter().map(|p| p.alpha()).max().unwrap();
        assert!(
            (101..=103).contains(&maximum_alpha),
            "pattern maximum alpha={maximum_alpha}"
        );
        assert!(
            native
                .pixels()
                .iter()
                .filter(|p| p.red() > 90 && p.green() == 0)
                .count()
                > 100
        );
        let reopened = crate::project::decode(&crate::project::encode(&doc).unwrap()).unwrap();
        assert_eq!(
            native.data(),
            crate::compositor::render_export(&reopened, 1)
                .unwrap()
                .data()
        );
        let exported = export(&reopened).unwrap();
        let tree = crate::svg_source::scene(&exported).unwrap();
        let mut portable = tiny_skia::Pixmap::new(140, 80).unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut portable.as_mut(),
        );
        let mean = native
            .data()
            .iter()
            .zip(portable.data())
            .map(|(a, b)| a.abs_diff(*b) as f64)
            .sum::<f64>()
            / native.data().len() as f64;
        assert!(mean < 0.1, "native/export mean={mean}");
    }

    #[test]
    fn project_type_exports_its_glyphs_without_requiring_the_brand_font() {
        let mut run = crate::geom::TypeRun {
            content: "Brand Ω".into(),
            origin: Pt::new(20., 80.),
            px: 48.,
            ..Default::default()
        };
        run.contours = crate::text::shape(&run);
        assert!(!run.contours.is_empty());
        // A saved glyph outline remains exportable even without its font kit.
        run.font = "omatype:missing-on-this-machine".into();
        let mut shape = Shape::new(Geom::Text(run), Style::default());
        shape.rotation = 0.2;
        let expected = path_data(&shape);
        let mut doc = Document::new("Portable type", 4., 3., 72.);
        doc.layers = vec![Layer::vector("Type")];
        doc.layers[0].kind.shapes_mut().unwrap().push(shape.clone());

        let svg = export(&doc).unwrap();
        assert!(svg.contains(&format!("d=\"{expected}\"")), "{svg}");
        assert!(svg.contains("transform=\"rotate("));
        assert!(!svg.contains("<text") && !svg.contains("font-family"));
        assert_eq!(doc.layers[0].kind.shapes().unwrap()[0].geom, shape.geom);

        if let Geom::Text(run) = &mut doc.layers[0].kind.shapes_mut().unwrap()[0].geom {
            run.font.clear();
        }
        assert!(export(&doc).unwrap().contains("<text"));
    }

    #[test]
    fn svg_contains_path() {
        let mut doc = Document::new("t", 100.0, 100.0, 72.0);
        apply(
            &mut doc,
            &Cmd::AddShape {
                layer: 1,
                shape: Shape::new(
                    Geom::Rect {
                        origin: Pt::new(10.0, 10.0),
                        size: Pt::new(40.0, 20.0),
                        radius: 0.0,
                    },
                    Style::default(),
                ),
            },
        );
        let s = export(&doc).unwrap();
        assert!(s.contains("<path") || s.contains("<rect"), "{s}");
        assert!(s.contains("viewBox"));
    }

    #[test]
    fn svg_writes_layer_fx() {
        let mut doc = Document::new("t", 400.0, 300.0, 72.0);
        apply(
            &mut doc,
            &Cmd::AddShape {
                layer: 1,
                shape: Shape::new(
                    Geom::Rect {
                        origin: Pt::new(40.0, 40.0),
                        size: Pt::new(120.0, 80.0),
                        radius: 0.0,
                    },
                    Style::default(),
                ),
            },
        );
        doc.layers[1].filters.enabled = true;
        doc.layers[1].filters.items = vec![
            crate::filter::Fx::Shadow {
                blend: crate::color::Blend::Normal,
                opacity: 1.,
                knockout: true,
                spread: 0.,
                dx: 50.0,
                dy: 55.0,
                blur: 22.0,
                color: crate::color::Rgba::BLACK,
            },
            crate::filter::Fx::Blur { std: 29.0 },
        ];
        let s = export(&doc).unwrap();
        assert!(s.contains("<filter"), "defs must include a filter");
        assert!(s.contains("feGaussianBlur"), "{s}");
        assert!(s.contains("feOffset"), "{s}");
        assert!(s.contains("filter=\"url(#oma-fx-"), "{s}");
        assert!(s.contains("userSpaceOnUse"), "{s}");
        assert!(!s.contains("feDropShadow"));
    }

    #[test]
    fn svg_path_keeps_cubics() {
        use crate::geom::Anchor;
        let mut doc = Document::new("t", 200.0, 200.0, 72.0);
        apply(
            &mut doc,
            &Cmd::AddShape {
                layer: 1,
                shape: Shape::new(
                    crate::geom::Geom::Path {
                        anchors: vec![
                            Anchor::corner(crate::geom::Pt::new(10.0, 10.0)),
                            Anchor::smooth(
                                crate::geom::Pt::new(80.0, 40.0),
                                crate::geom::Pt::new(20.0, 10.0),
                            ),
                        ],
                        closed: false,
                    },
                    Style::default(),
                ),
            },
        );
        let s = export(&doc).unwrap();
        assert!(s.contains(" C ") || s.contains("C "), "{s}");
    }

    #[test]
    fn logo_oma_roundtrip_structure() {
        let path =
            crate::test_support::workspace_root().join("tests/fixtures/legacy-media/logo.oma");
        let doc = crate::project::load_from(&path).expect("legacy logo fixture");
        let s = export(&doc).unwrap();
        assert!(s.contains("<svg"));
        assert!(s.contains("viewBox"));
        assert!(s.contains("<path") || s.contains("<rect") || s.contains("<ellipse"));
        assert!(
            !s.contains("<image"),
            "blank paper raster must not steal the SVG thumbnail"
        );
        assert!(s.contains("fill=\"none\""), "{s}");
        assert!(
            s.contains("stroke=\"#"),
            "opaque stroke must be hex, got {s}"
        );
    }

    #[test]
    fn opaque_fill_is_hex_not_rgba() {
        let mut doc = Document::new("t", 100.0, 100.0, 72.0);
        apply(
            &mut doc,
            &Cmd::AddShape {
                layer: 1,
                shape: Shape::new(
                    Geom::Rect {
                        origin: Pt::new(10.0, 10.0),
                        size: Pt::new(40.0, 20.0),
                        radius: 0.0,
                    },
                    crate::document::Style {
                        fill: Fill::Solid(crate::color::Rgba::rgb(0, 0, 0)),
                        stroke: None,
                    },
                ),
            },
        );
        let s = export(&doc).unwrap();
        assert!(s.contains("fill=\"#000000\""), "{s}");
        assert!(!s.contains("rgba(0,0,0"), "{s}");
    }

    fn rotating_gradient(kind: crate::gradient::GradientKind) -> SvgExport {
        let mut doc = Document::new("Gradient", 200.0, 120.0, 72.0);
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(10.0, 10.0),
                size: Pt::new(80.0, 40.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Gradient(crate::gradient::Gradient::new(
                    kind,
                    crate::color::Rgba::rgb(20, 40, 200),
                    crate::color::Rgba::rgb(240, 180, 40),
                )),
                stroke: None,
            },
        );
        shape.name = "Swatch".into();
        let id = shape.id;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.layers[1].name = "Art".into();
        doc.motion.duration = 1.0;
        doc.motion.set_key(
            id,
            crate::motion::Prop::GradientAngle,
            0.0,
            0.0,
            crate::motion::Ease::Linear,
        );
        doc.motion.set_key(
            id,
            crate::motion::Prop::GradientAngle,
            1.0,
            90.0,
            crate::motion::Ease::Linear,
        );
        animated_export(&doc).unwrap()
    }

    #[test]
    fn rotating_linear_gradient_is_an_animate_transform() {
        let report = rotating_gradient(crate::gradient::GradientKind::Linear);
        assert!(
            report.warnings.is_empty(),
            "a rotating gradient is expressible: {:?}",
            report.warnings
        );
        let parsed = roxmltree::Document::parse(&report.svg).expect("svg");
        let spin = parsed
            .descendants()
            .find(|node| {
                node.tag_name().name() == "animateTransform"
                    && node.attribute("attributeName") == Some("gradientTransform")
            })
            .expect("animateTransform");
        assert_eq!(spin.attribute("type"), Some("rotate"));
        assert_eq!(
            spin.parent().unwrap().tag_name().name(),
            "linearGradient",
            "{}",
            report.svg
        );
        let angles: Vec<f32> = spin
            .attribute("values")
            .unwrap()
            .split(';')
            .filter_map(|sample| sample.split_whitespace().next()?.parse().ok())
            .collect();
        assert!(
            angles
                .windows(2)
                .any(|pair| (pair[0] - pair[1]).abs() > 1.0),
            "values must change: {angles:?}"
        );
        assert!(angles.iter().any(|angle| angle.abs() < 0.01), "{angles:?}");
        assert!(
            angles.iter().any(|angle| (angle - 90.0).abs() < 0.01),
            "{angles:?}"
        );
        let gradient = spin.parent().unwrap();
        let y1: f32 = gradient.attribute("y1").unwrap().parse().unwrap();
        let y2: f32 = gradient.attribute("y2").unwrap().parse().unwrap();
        assert!(
            (y1 - y2).abs() < 0.01,
            "the designed gradient stays put, got y1={y1} y2={y2}"
        );
        assert!(report.svg.contains("@keyframes"), "{}", report.svg);
    }

    #[test]
    fn rotating_radial_gradient_spins_around_its_center() {
        let report = rotating_gradient(crate::gradient::GradientKind::Radial);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let parsed = roxmltree::Document::parse(&report.svg).unwrap();
        let spin = parsed
            .descendants()
            .find(|node| node.tag_name().name() == "animateTransform")
            .expect("animateTransform");
        assert_eq!(spin.parent().unwrap().tag_name().name(), "radialGradient");
        let values = spin.attribute("values").unwrap();
        let angles: Vec<f32> = values
            .split(';')
            .filter_map(|sample| sample.split_whitespace().next()?.parse().ok())
            .collect();
        assert!(
            angles
                .windows(2)
                .any(|pair| (pair[0] - pair[1]).abs() > 1.0),
            "{values}"
        );
        assert!(
            values.contains("50.0000") && values.contains("30.0000"),
            "{values}"
        );
    }

    #[test]
    fn unsupported_effect_names_the_shape_and_layer() {
        let mut doc = Document::new("Effects", 120.0, 80.0, 72.0);
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(12.0, 12.0),
                size: Pt::new(40.0, 24.0),
                radius: 0.0,
            },
            Style::default(),
        );
        shape.name = "Badge".into();
        shape.filters.items.push(crate::filter::Fx::Turbulence {
            fractal: true,
            base: 0.04,
            octaves: 2,
            seed: 1,
        });
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.layers[1].name = "Art".into();
        doc.layers[1]
            .filters
            .items
            .push(crate::filter::Fx::Displacement {
                scale: 12.0,
                x_ch: 0,
                y_ch: 1,
            });
        let report = animated_export(&doc).unwrap();
        roxmltree::Document::parse(&report.svg).expect("svg");
        assert!(
            report.warnings.iter().any(|warning| {
                warning.contains("Turbulence")
                    && warning.contains("Badge")
                    && warning.contains("Art")
            }),
            "{:?}",
            report.warnings
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| { warning.contains("Displacement") && warning.contains("Art") }),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn flattened_pixels_and_unmapped_motion_are_named() {
        let mut doc = Document::new("Mixed", 80.0, 80.0, 72.0);
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(8.0, 8.0),
                size: Pt::new(30.0, 20.0),
                radius: 0.0,
            },
            Style::default(),
        );
        shape.name = "Badge".into();
        let id = shape.id;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.layers[1].name = "Art".into();
        doc.layers[1]
            .filters
            .items
            .push(crate::filter::Fx::ColorMatrix { values: [0.0; 20] });
        doc.motion.set_key(
            id,
            crate::motion::Prop::StrokeWidth,
            1.0,
            6.0,
            crate::motion::Ease::Linear,
        );
        let mut photo = Layer::raster("Photo", 4, 4).unwrap();
        if let LayerKind::Raster { pixels, .. } = &mut photo.kind {
            pixels.bytes_mut().unwrap().fill(255);
        }
        doc.layers.push(photo);
        let report = animated_export(&doc).unwrap();
        roxmltree::Document::parse(&report.svg).expect("svg");
        assert!(
            report.warnings.iter().any(|warning| {
                warning.contains("Stroke width")
                    && warning.contains("Badge")
                    && warning.contains("Art")
            }),
            "{:?}",
            report.warnings
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| { warning.contains("Photo") && warning.contains("flattened") }),
            "{:?}",
            report.warnings
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("Color matrix") && warning.contains("Art")),
            "{:?}",
            report.warnings
        );
        assert!(
            report
                .warnings
                .iter()
                .all(|warning| !warning.contains("Gradient")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn animated_stroke_reveal_keeps_open_compound_contours_open() {
        let shape = Shape::new(
            Geom::Paths {
                paths: vec![
                    crate::geom::PathContour {
                        anchors: vec![
                            crate::geom::Anchor::corner(Pt::new(10., 10.)),
                            crate::geom::Anchor::corner(Pt::new(40., 10.)),
                            crate::geom::Anchor::corner(Pt::new(40., 40.)),
                        ],
                        closed: true,
                    },
                    crate::geom::PathContour {
                        anchors: vec![
                            crate::geom::Anchor::corner(Pt::new(80., 20.)),
                            crate::geom::Anchor::corner(Pt::new(140., 20.)),
                            crate::geom::Anchor::corner(Pt::new(140., 50.)),
                        ],
                        closed: false,
                    },
                ],
                winding: true,
            },
            Style {
                fill: Fill::None,
                stroke: Some(crate::document::Stroke::default()),
            },
        );
        let id = shape.id;
        let mut doc = Document::new("Reveal", 200., 120., 72.);
        doc.layers[1].kind.shapes_mut().unwrap().push(shape);
        doc.motion.duration = 1.0;
        doc.motion.set_key(
            id,
            crate::motion::Prop::StrokeReveal,
            0.0,
            0.0,
            crate::motion::Ease::Linear,
        );
        doc.motion.set_key(
            id,
            crate::motion::Prop::StrokeReveal,
            1.0,
            1.0,
            crate::motion::Ease::Linear,
        );
        let svg = animated_export(&doc).unwrap().svg;
        let mask = svg
            .split(&format!("<mask id=\"oma-stroke-reveal-{id}\""))
            .nth(1)
            .unwrap_or_else(|| panic!("missing stroke reveal mask: {svg}"))
            .split("</mask>")
            .next()
            .unwrap();
        let open = mask
            .split("d=\"M 80.000 20.000")
            .nth(1)
            .unwrap_or_else(|| panic!("missing open contour in reveal mask: {mask}"));
        let d = open.split('"').next().unwrap();
        assert!(
            !d.contains('Z'),
            "open contour was closed in the reveal mask: {d}"
        );
        assert!(
            mask.contains("stroke-dasharray=\"90.00000 90.00000\""),
            "open contour length included the closing segment: {mask}"
        );
    }
}

#[cfg(test)]
mod mask_tests {
    use super::*;
    use crate::document::Pixels;
    use base64::Engine as _;

    #[test]
    fn svg_masks_preserve_luminance_alpha_placement_and_filter_order() {
        let mut doc = Document::new("Mask export", 160.0, 120.0, 72.0);
        doc.transparent = true;
        let mut layer = Layer::raster("Masked image", 4, 2).unwrap();
        if let LayerKind::Raster {
            pixels,
            origin,
            size,
            rotation,
            ..
        } = &mut layer.kind
        {
            pixels.replace_bytes([255, 0, 0, 255].repeat(8)).unwrap();
            *origin = Pt::new(40.0, 30.0);
            *size = Pt::new(80.0, 40.0);
            *rotation = std::f32::consts::FRAC_PI_2;
        }
        let mask_data = [
            0, 0, 0, 255, 255, 255, 255, 64, 128, 128, 128, 128, 255, 255, 255, 255,
        ]
        .repeat(2);
        layer.mask = Some(Pixels::from_rgba(4, 2, mask_data.clone()).unwrap());
        layer
            .filters
            .items
            .push(crate::filter::Fx::Blur { std: 2.0 });
        let id = layer.id;
        doc.layers = vec![layer];
        let svg = export(&doc).unwrap();
        let mask = svg
            .split("<mask ")
            .nth(1)
            .unwrap()
            .split("</mask>")
            .next()
            .unwrap();
        assert!(mask.contains("mask-type=\"luminance\""));
        assert!(mask.contains("color-interpolation=\"sRGB\""));
        let matrix: Vec<f32> = mask
            .split("matrix(")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap()
            .split_whitespace()
            .map(|value| value.parse().unwrap())
            .collect();
        assert_eq!(matrix.len(), 6);
        for (actual, expected) in matrix.iter().zip([0.0, 20.0, -20.0, 0.0, 100.0, 10.0]) {
            assert!(
                (actual - expected).abs() < 0.001,
                "mask placement: {matrix:?}"
            );
        }
        let b64 = mask
            .split("data:image/png;base64,")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        assert_eq!(
            image::load_from_memory(&png).unwrap().to_rgba8().into_raw(),
            mask_data
        );
        let filter = svg.find(&format!(" filter=\"url(#oma-fx-{id})\"")).unwrap();
        let masking = svg
            .find(&format!("<g mask=\"url(#oma-mask-{id})\""))
            .unwrap();
        assert!(
            filter < masking,
            "mask must be nested inside the outer filter group"
        );
        let decoded = crate::project::decode(&crate::project::encode(&doc).unwrap()).unwrap();
        assert_eq!(
            decoded.layers[0].mask.as_ref().unwrap().data.as_slice(),
            mask_data
        );
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod motion_tests;
