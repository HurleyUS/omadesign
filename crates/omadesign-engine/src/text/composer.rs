//! Shared positioned composition. Rendering, editing and export consume this layout.
use super::*;
use crate::geom::{BreakMode, LastLine, ParagraphStyle, TextAlign};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutGlyph {
    pub id: u16,
    pub cluster: usize,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub is_space: bool,
    pub hscale: f32,
    pub vscale: f32,
    /// 0 keeps the horizontal pen. 1 stands upright in a column. 2 lies on its side.
    pub turn: u8,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutLine {
    pub text: String,
    pub hyphenated: bool,
    pub start: usize,
    pub end: usize,
    pub paragraph: usize,
    pub last: bool,
    pub baseline: f32,
    pub height: f32,
    pub offset: f32,
    pub width: f32,
    pub natural_width: f32,
    pub glyphs: Vec<LayoutGlyph>,
    pub carets: Vec<(usize, f32)>,
}
impl LayoutLine {
    pub fn caret_x(&self, index: usize) -> f32 {
        self.carets
            .iter()
            .min_by_key(|(i, _)| i.abs_diff(index))
            .map_or(self.offset, |(_, x)| *x)
    }
}

pub fn paragraph_style(run: &TypeRun, index: usize) -> ParagraphStyle {
    let start = run
        .content
        .chars()
        .take(index)
        .enumerate()
        .filter_map(|(i, c)| (c == '\n').then_some(i + 1))
        .last()
        .unwrap_or(0);
    run.paragraphs
        .iter()
        .find(|p| p.start == start)
        .cloned()
        .unwrap_or(ParagraphStyle {
            start,
            align: run.align,
            ..Default::default()
        })
}

/// Pure layout; geometry flows may clone a run, clear their layout cache and call this.
pub fn compose_plain(run: &TypeRun) -> Arc<Vec<LayoutLine>> {
    compose(run)
}
pub fn compose(run: &TypeRun) -> Arc<Vec<LayoutLine>> {
    type Cache = HashMap<(String, u64), Arc<Vec<LayoutLine>>>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let mut encoded = serde_json::to_string(run).unwrap_or_default();
    if !run.inlines.is_empty() {
        for paint in &run.inline_paint {
            encoded.push_str(&format!("\n{}:{:.4}", paint.at, paint.advance));
        }
    }
    let key = (
        encoded,
        FONT_REVISION.load(std::sync::atomic::Ordering::Relaxed),
    );
    let cache = CACHE.get_or_init(Default::default);
    if let Some(lines) = cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned()
    {
        return lines;
    }
    if run.vertical && run.frame.is_none() && run.on_path.is_none() {
        let mut flat = run.clone();
        flat.vertical = false;
        flat.wrap_width = None;
        let horizontal = compose(&flat);
        let stacked = super::vertical::stack_point(run, &horizontal);
        let result = Arc::new(stacked);
        let mut stored = cache.lock().unwrap_or_else(|e| e.into_inner());
        if stored.len() >= 256 {
            stored.clear();
        }
        stored.insert(key, result.clone());
        return result;
    }
    let bytes = resolve_path(run).and_then(|p| font_bytes(&p));
    let face = bytes
        .as_ref()
        .and_then(|b| super::variations::shaping_face(b, &run.font_variations));
    let mut lines: Vec<LayoutLine> = Vec::new();
    let mut base = 0;

    for paragraph in run.content.split('\n') {
        let style = paragraph_style(run, base);
        let measure = run
            .wrap_width
            .filter(|w| w.is_finite() && *w > 0. && style.break_mode != BreakMode::KeepAll);
        let mut boundaries = Vec::new();
        let mut start = 0;
        let mut consecutive_hyphens = 0;
        while start < paragraph.len() {
            let rest = &paragraph[start..];
            let start_char = base + paragraph[..start].chars().count();
            let Some(width) = measure else {
                boundaries.push((start, paragraph.len(), false));
                break;
            };
            let mut candidates: Vec<(usize, bool)> = if style.break_mode == BreakMode::BreakAll {
                rest.grapheme_indices(true)
                    .map(|(i, g)| (i + g.len(), false))
                    .collect()
            } else {
                unicode_linebreak::linebreaks(rest)
                    .map(|(i, _)| (i, rest[..i].ends_with('\u{ad}')))
                    .collect()
            };
            // A soft hyphen is available even when automatic hyphenation is disabled.
            for (i, c) in rest.char_indices() {
                if c == '\u{ad}' {
                    candidates.push((i + c.len_utf8(), true));
                }
            }
            if style.hyphenate {
                let settings = style.hyphen.clone().unwrap_or_default();
                if settings.max_consecutive == 0 || consecutive_hyphens < settings.max_consecutive {
                    let words: Vec<_> = rest.unicode_word_indices().collect();
                    for (index, &(word_byte, word)) in words.iter().enumerate() {
                        if !settings.last_word && index + 1 == words.len() {
                            continue;
                        }
                        for offset in hyphen_points(word, &settings) {
                            let at = word_byte + char_to_byte(word, offset);
                            candidates.push((at, true));
                        }
                    }
                }
            }
            candidates.push((rest.len(), false));
            for (at, hyphen) in &mut candidates {
                if *at == rest.len() {
                    *hyphen = false;
                }
            }
            candidates.sort_unstable();
            candidates.dedup();
            let words: Vec<_> = rest
                .unicode_word_indices()
                .map(|(at, word)| (at, at + word.len()))
                .collect();
            candidates.retain(|(byte, hyphen)| {
                if style.break_mode == BreakMode::Word
                    && !hyphen
                    && words.iter().any(|(start, end)| start < byte && byte < end)
                {
                    return false;
                }
                if *byte == rest.len() {
                    return true;
                }
                let at = start_char + rest[..*byte].chars().count();
                !run.spans
                    .iter()
                    .any(|s| s.no_break && s.start < at && at < s.end)
                    && !rest[..*byte].ends_with(['\u{a0}', '\u{2011}', '\u{2060}'])
                    && !rest[*byte..].starts_with(['\u{a0}', '\u{2011}', '\u{2060}'])
            });
            let mut best = None;
            for &(byte, hyphen) in &candidates {
                let glyphs = shape_line(run, face.as_ref(), &rest[..byte], start_char, hyphen);
                if trim_width(&glyphs) <= width + 0.01 {
                    best = Some((byte, hyphen));
                } else if best.is_some() && !hyphen {
                    break;
                }
            }
            let mut chosen =
                best.unwrap_or_else(|| candidates.first().copied().unwrap_or((rest.len(), false)));
            if chosen.1 && !matches!(style.align, TextAlign::Justify { .. }) {
                let zone = style.hyphen.as_ref().map_or(0., |h| h.zone);
                if zone > 0. {
                    for &(byte, hyphen) in candidates.iter().rev() {
                        if !hyphen && byte < chosen.0 {
                            let used = trim_width(&shape_line(
                                run,
                                face.as_ref(),
                                &rest[..byte],
                                start_char,
                                false,
                            ));
                            if used <= width && width - used <= zone {
                                chosen = (byte, false);
                                break;
                            }
                        }
                    }
                }
            }
            if best.is_none() && style.overflow_wrap && style.break_mode != BreakMode::BreakAll {
                for (i, g) in rest.grapheme_indices(true) {
                    let byte = i + g.len();
                    let at = start_char + rest[..byte].chars().count();
                    if run
                        .spans
                        .iter()
                        .any(|s| s.no_break && s.start < at && at < s.end)
                    {
                        continue;
                    }
                    if rest[..byte].ends_with(['\u{a0}', '\u{2011}', '\u{2060}'])
                        || rest[byte..].starts_with(['\u{a0}', '\u{2011}', '\u{2060}'])
                    {
                        continue;
                    }
                    if trim_width(&shape_line(
                        run,
                        face.as_ref(),
                        &rest[..byte],
                        start_char,
                        false,
                    )) <= width
                        || i == 0
                    {
                        chosen = (byte, false);
                    } else {
                        break;
                    }
                }
            }
            boundaries.push((start, start + chosen.0, chosen.1));
            start += chosen.0;
            consecutive_hyphens = if chosen.1 { consecutive_hyphens + 1 } else { 0 };
        }
        if boundaries.is_empty() {
            boundaries.push((0, 0, false));
        }
        if let (Some(rule), Some(width)) = (&style.runt, measure) {
            let n = boundaries.len();
            if n >= 2 {
                let (a, b, _) = boundaries[n - 1];
                let tail = paragraph[a..b].trim();
                if tail.unicode_words().count() <= rule.words
                    || tail.chars().count() < rule.characters
                {
                    let (pa, _, _) = boundaries[n - 2];
                    let opportunities: Vec<_> = unicode_linebreak::linebreaks(&paragraph[pa..a])
                        .map(|(i, _)| pa + i)
                        .filter(|i| *i > pa && *i < a)
                        .filter(|i| {
                            !paragraph
                                .unicode_word_indices()
                                .any(|(start, word)| start < *i && *i < start + word.len())
                        })
                        .collect();
                    for split in opportunities.into_iter().rev() {
                        let at = base + paragraph[..split].chars().count();
                        if run
                            .spans
                            .iter()
                            .any(|s| s.no_break && s.start < at && at < s.end)
                            || paragraph[..split].ends_with(['\u{a0}', '\u{2011}', '\u{2060}'])
                            || paragraph[split..].starts_with(['\u{a0}', '\u{2011}', '\u{2060}'])
                        {
                            continue;
                        }

                        let candidate = paragraph[split..b].trim();
                        if candidate.unicode_words().count() <= rule.words
                            || candidate.chars().count() < rule.characters
                        {
                            continue;
                        }
                        if trim_width(&shape_line(
                            run,
                            face.as_ref(),
                            &paragraph[split..b],
                            base + paragraph[..split].chars().count(),
                            false,
                        )) <= width
                        {
                            boundaries[n - 2].1 = split;
                            boundaries[n - 2].2 = false;
                            boundaries[n - 1].0 = split;
                            break;
                        }
                    }
                }
            }
        }
        for (i, &(a, b, hyphen)) in boundaries.iter().enumerate() {
            let source = &paragraph[a..b];
            let start = base + paragraph[..a].chars().count();
            let end = start + source.chars().count();
            let mut glyphs = shape_line(run, face.as_ref(), source, start, hyphen);
            let natural_width = trim_width(&glyphs);
            let last = i + 1 == boundaries.len();
            let mut width = natural_width;
            let mut offset = 0.;
            let effective = if measure.is_none() && matches!(style.align, TextAlign::Justify { .. })
            {
                TextAlign::Start
            } else {
                style.align
            };
            let justify = matches!(
                effective,
                TextAlign::Justify {
                    last: LastLine::Justify
                }
            ) || (!last && matches!(effective, TextAlign::Justify { .. }));
            if justify {
                if let Some(target) = measure {
                    width = justify_glyphs(&mut glyphs, target, &style, run.px);
                }
            } else {
                let align = match effective {
                    TextAlign::Justify {
                        last: LastLine::Center,
                    } => TextAlign::Center,
                    TextAlign::Justify {
                        last: LastLine::End,
                    } => TextAlign::End,
                    TextAlign::Justify { .. } => TextAlign::Start,
                    other => other,
                };
                let remaining = measure.map_or(-width, |m| (m - width).max(0.));
                offset = match align {
                    TextAlign::Center => remaining * 0.5,
                    TextAlign::End => remaining,
                    _ => 0.,
                };
            }
            let height = (start..end)
                .map(|i| {
                    let m = super::character_metrics(run, i);
                    m.leading.unwrap().pixels(m.px.unwrap_or(run.px))
                })
                .fold(0., f32::max)
                .max(if start == end { run.line_height() } else { 1. });
            let baseline = lines
                .last()
                .map_or(0., |previous| previous.baseline + height);

            for glyph in &mut glyphs {
                glyph.x += offset;
                glyph.y += baseline;
            }
            let mut carets = Vec::new();
            for (byte, _) in source
                .grapheme_indices(true)
                .chain(std::iter::once((source.len(), "")))
            {
                let ch = start + source[..byte].chars().count();
                let x = cluster_x(&glyphs, ch, end, offset, width);
                carets.push((ch, x));
            }
            lines.push(LayoutLine {
                text: source.to_owned(),
                hyphenated: hyphen,
                start,
                end,
                paragraph: base,
                last,
                baseline,
                height,
                offset,
                width,
                natural_width,
                glyphs,
                carets,
            });
        }
        base += paragraph.chars().count() + 1;
    }
    let result = Arc::new(lines);
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 256 {
        cache.clear();
    }
    cache.insert(key, result.clone());
    result
}

// Pattern and discretionary breaks share source-preserving candidate handling.
fn hyphen_points(word: &str, settings: &crate::geom::HyphenSettings) -> Vec<usize> {
    super::hyphenation::hyphen_points(word, settings)
}

fn cluster_x(glyphs: &[LayoutGlyph], ch: usize, end: usize, offset: f32, width: f32) -> f32 {
    if ch >= end {
        return glyphs
            .last()
            .map_or(offset, |g| g.x + g.advance)
            .max(offset + width);
    }
    if let Some(g) = glyphs.iter().find(|g| g.cluster == ch) {
        return g.x;
    }
    let prev = glyphs.iter().rev().find(|g| g.cluster < ch);
    let next = glyphs.iter().find(|g| g.cluster > ch);
    match (prev, next) {
        (Some(a), Some(b)) => {
            a.x + (b.x - a.x) * (ch - a.cluster) as f32 / (b.cluster - a.cluster) as f32
        }
        (Some(a), None) => {
            a.x + a.advance * (ch - a.cluster) as f32 / (end - a.cluster).max(1) as f32
        }
        _ => offset,
    }
}

fn shape_line(
    run: &TypeRun,
    face: Option<&rustybuzz::Face<'_>>,
    text: &str,
    start: usize,
    hyphen: bool,
) -> Vec<LayoutGlyph> {
    let count = text.chars().count();
    let mut cuts = vec![0, count];
    for span in &run.spans {
        if span.font.is_some() || span.px.is_some() || span.font_variations.is_some() {
            cuts.extend([
                span.start.saturating_sub(start).min(count),
                span.end.saturating_sub(start).min(count),
            ]);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.retain(|&at| {
        at == 0 || at == count || {
            let a = run.character_style(start + at - 1);
            let b = run.character_style(start + at);
            (
                a.font.unwrap_or_else(|| run.font.clone()),
                a.px.unwrap_or(run.px),
                super::variations::at(run, start + at - 1),
            ) != (
                b.font.unwrap_or_else(|| run.font.clone()),
                b.px.unwrap_or(run.px),
                super::variations::at(run, start + at),
            )
        }
    });
    if cuts.len() <= 2
        && run.character_style(start).font.is_none()
        && run.character_style(start).px.is_none()
        && run
            .spans
            .iter()
            .find(|s| s.start <= start && start < s.end)
            .is_none_or(|s| s.font_variations.is_none())
    {
        return shape_line_uniform(run, face, text, start, hyphen);
    }
    let mut glyphs = Vec::new();
    let mut pen = 0.;
    for pair in cuts.windows(2) {
        let style = run.character_style(start + pair[0]);
        let mut part = run.clone();
        part.font = style.font.unwrap_or_else(|| run.font.clone());
        part.font_variations = super::variations::at(run, start + pair[0]);
        part.px = style.px.unwrap_or(run.px);
        part.align = TextAlign::Start;
        part.paragraphs = vec![ParagraphStyle {
            start: paragraph_style(run, start).start,
            word_spacing: [100.; 3],
            ..Default::default()
        }];
        let bytes = resolve_path(&part).and_then(|path| font_bytes(&path));
        let face = bytes
            .as_ref()
            .and_then(|bytes| super::variations::shaping_face(bytes, &part.font_variations));
        let fragment = &text[char_to_byte(text, pair[0])..char_to_byte(text, pair[1])];
        let mut next = shape_line_uniform(
            &part,
            face.as_ref(),
            fragment,
            start + pair[0],
            hyphen && pair[1] == count,
        );
        let width = next.last().map_or(0., |g| g.x + g.advance);
        for glyph in &mut next {
            glyph.x += pen;
        }
        if pair[0] > 0 {
            let index = start + pair[0];
            let boundary = run.manual_kern.get(&index).copied().unwrap_or(0.) * part.px / 1000.;
            for glyph in &mut next {
                glyph.x += boundary;
            }
            pen += boundary;
        }
        glyphs.extend(next);
        pen += width;
    }
    paragraph_adjustments(run, start, &mut glyphs);
    glyphs
}

fn shape_font_line(
    run: &TypeRun,
    face: Option<&rustybuzz::Face<'_>>,
    text: &str,
    start: usize,
    hyphen: bool,
) -> Vec<LayoutGlyph> {
    let mut visible = String::new();
    let mut mapping = Vec::new();
    for (i, c) in text.chars().enumerate() {
        if c != '\u{ad}' {
            mapping.push((visible.len(), start + i, c));
            visible.push(c);
        }
    }
    if hyphen {
        mapping.push((
            visible.len(),
            start + text.chars().count().saturating_sub(1),
            '-',
        ));
        visible.push('-');
    }
    let Some(face) = face else {
        return mapping
            .iter()
            .enumerate()
            .map(|(i, (_, ch, c))| LayoutGlyph {
                id: 0,
                cluster: *ch,
                x: i as f32 * run.px * 0.55,
                y: 0.,
                advance: run.px * 0.55,
                is_space: *c == ' ',
                hscale: 1.,
                vscale: 1.,
                turn: 0,
            })
            .collect();
    };
    let scale = run.px.max(1.) / face.units_per_em() as f32;
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(&visible);
    buffer.set_direction(rustybuzz::Direction::LeftToRight);
    let shaped = rustybuzz::shape(
        face,
        &super::opentype::ranged_features(run, &mapping, visible.len()),
        buffer,
    );
    let mut pen = 0.;
    let mut result: Vec<LayoutGlyph> = Vec::new();
    let mut previous_cluster = None;
    let mut previous_untracked_advance = 0.;
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let (_, cluster, c) = mapping
            .iter()
            .rev()
            .find(|(byte, _, _)| *byte <= info.cluster as usize)
            .copied()
            .unwrap_or((0, start, ' '));
        let metrics = super::character_metrics(run, cluster);
        let hscale = metrics.hscale.unwrap().clamp(1., 1000.) / 100.;
        let vscale = metrics.vscale.unwrap().clamp(1., 1000.) / 100.;
        if previous_cluster != Some(cluster) {
            if previous_cluster.is_some() {
                pen += run.manual_kern.get(&cluster).copied().unwrap_or(0.) * run.px / 1000.;
            }
            if metrics.kerning == Some(crate::geom::KernMode::Optical)
                && c != ' '
                && let Some(left) = result.last().filter(|g| !g.is_space)
            {
                pen += super::metrics::optical_adjustment(
                    run,
                    left,
                    previous_untracked_advance,
                    info.glyph_id as u16,
                    hscale,
                );
            }
        }
        let untracked_advance = pos.x_advance as f32 * scale * hscale;
        let advance = untracked_advance + metrics.tracking.unwrap() * run.px / 1000.;
        result.push(LayoutGlyph {
            id: info.glyph_id as u16,
            cluster,
            x: pen + pos.x_offset as f32 * scale * hscale,
            y: -pos.y_offset as f32 * scale * vscale - metrics.baseline_shift.unwrap(),
            advance,
            is_space: c == ' ' || c == '\t',
            hscale,
            vscale,
            turn: 0,
        });
        pen += advance;
        previous_cluster = Some(cluster);
        previous_untracked_advance = untracked_advance;
    }
    result
}

/// Shape one line, giving each inline symbol its own advance instead of a font glyph.
/// Args: run, face, line text, character index of the line and whether it ends in a hyphen. Returns positioned glyphs before paragraph spacing.
fn shape_line_uniform(
    run: &TypeRun,
    face: Option<&rustybuzz::Face<'_>>,
    text: &str,
    start: usize,
    hyphen: bool,
) -> Vec<LayoutGlyph> {
    let mut result = if text.chars().any(|c| c == '\u{FFFC}') {
        shape_inline_line(run, face, text, start, hyphen)
    } else {
        shape_font_line(run, face, text, start, hyphen)
    };
    paragraph_adjustments(run, start, &mut result);
    result
}

fn shape_inline_line(
    run: &TypeRun,
    face: Option<&rustybuzz::Face<'_>>,
    text: &str,
    start: usize,
    hyphen: bool,
) -> Vec<LayoutGlyph> {
    let mut glyphs = Vec::new();
    let mut pen = 0.;
    let mut buf = String::new();
    let mut buf_at = 0usize;
    for (index, ch) in text.chars().enumerate() {
        if ch != '\u{FFFC}' {
            if buf.is_empty() {
                buf_at = index;
            }
            buf.push(ch);
            continue;
        }
        pen = flush_inline_text(run, face, &buf, start + buf_at, false, &mut glyphs, pen);
        buf.clear();
        let advance = inline_advance(run, start + index);
        glyphs.push(LayoutGlyph {
            id: 0,
            cluster: start + index,
            x: pen,
            y: 0.,
            advance,
            is_space: false,
            hscale: 1.,
            vscale: 1.,
            turn: 0,
        });
        pen += advance;
    }
    flush_inline_text(run, face, &buf, start + buf_at, hyphen, &mut glyphs, pen);
    glyphs
}

fn flush_inline_text(
    run: &TypeRun,
    face: Option<&rustybuzz::Face<'_>>,
    text: &str,
    start: usize,
    hyphen: bool,
    glyphs: &mut Vec<LayoutGlyph>,
    pen: f32,
) -> f32 {
    if text.is_empty() {
        return pen;
    }
    let part = shape_font_line(run, face, text, start, hyphen);
    let width = part.last().map_or(0., |glyph| glyph.x + glyph.advance);
    for mut glyph in part {
        glyph.x += pen;
        glyphs.push(glyph);
    }
    pen + width
}

/// Width of one inline symbol. A resolved symbol uses its art. Anything else uses the font size.
/// Args: story and character index. Returns the advance in pixels.
fn inline_advance(run: &TypeRun, cluster: usize) -> f32 {
    if let Some(paint) = run.inline_paint.iter().find(|paint| paint.at == cluster) {
        if paint.advance.is_finite() && paint.advance >= 0. {
            return paint.advance;
        }
    }
    let scale = run
        .inlines
        .iter()
        .find(|item| item.at == cluster)
        .map(|item| item.scale)
        .unwrap_or(1.);
    let px = run.character_style(cluster).px.unwrap_or(run.px).max(1.);
    let scale = if scale.is_finite() && scale > 0. && scale <= 100. {
        scale
    } else {
        1.
    };
    px * scale
}

fn paragraph_adjustments(run: &TypeRun, start: usize, result: &mut [LayoutGlyph]) {
    let style = paragraph_style(run, start);
    if matches!(style.align, TextAlign::Justify { .. })
        && run.wrap_width.is_some()
        && style.break_mode != BreakMode::KeepAll
        && let Some(last) = result.last_mut()
    {
        last.advance -= super::character_metrics(run, last.cluster)
            .tracking
            .unwrap()
            * run.px
            / 1000.;
    }
    let n = result.len();
    let mut added = 0.;
    for (i, g) in result.iter_mut().enumerate() {
        g.x += added;
        let extra = (if g.is_space {
            g.advance * (style.word_spacing[1] / 100. - 1.)
        } else {
            0.
        }) + if i + 1 < n {
            run.character_style(g.cluster).px.unwrap_or(run.px) * style.letter_spacing[1] / 100.
        } else {
            0.
        };
        g.advance += extra;
        added += extra;
    }
}
fn trim_width(glyphs: &[LayoutGlyph]) -> f32 {
    glyphs
        .iter()
        .rfind(|g| !g.is_space)
        .map_or(0., |g| g.x + g.advance)
}
fn justify_glyphs(glyphs: &mut [LayoutGlyph], target: f32, style: &ParagraphStyle, px: f32) -> f32 {
    let count = glyphs
        .iter()
        .rposition(|g| !g.is_space)
        .map_or(0, |i| i + 1);
    if count == 0 {
        return 0.;
    }
    let natural = trim_width(glyphs);
    let mut old_pen = 0.;
    let offsets: Vec<_> = glyphs
        .iter()
        .map(|g| {
            let offset = g.x - old_pen;
            old_pen += g.advance;
            offset
        })
        .collect();
    let spaces: Vec<_> = glyphs[..count]
        .iter()
        .enumerate()
        .filter(|(_, g)| g.is_space)
        .map(|(i, g)| (i, g.advance / (style.word_spacing[1] / 100.).max(0.01)))
        .collect();
    let total_space: f32 = spaces.iter().map(|(_, v)| v).sum();
    let mut remaining = target - natural;
    let word_delta = remaining.clamp(
        total_space * ((style.word_spacing[0] - style.word_spacing[1]) / 100.),
        total_space * ((style.word_spacing[2] - style.word_spacing[1]) / 100.),
    );
    if total_space > 0. {
        for (i, width) in spaces {
            glyphs[i].advance += word_delta * width / total_space;
        }
        remaining -= word_delta;
    }
    let gaps = count.saturating_sub(1);
    if gaps > 0 {
        let letter = (remaining / gaps as f32).clamp(
            px * (style.letter_spacing[0] - style.letter_spacing[1]) / 100.,
            px * (style.letter_spacing[2] - style.letter_spacing[1]) / 100.,
        );
        for g in &mut glyphs[..gaps] {
            g.advance += letter;
        }
    }
    let mut pen = 0.;
    for (glyph, offset) in glyphs.iter_mut().zip(offsets) {
        glyph.x = pen + offset;
        pen += glyph.advance;
    }
    glyphs[count - 1].x + glyphs[count - 1].advance
}

/// Resolve a glyph through the shared font cache.
/// Args: run and positioned glyph. Returns its font outline and document-unit scale.
pub(super) fn glyph_outline(
    run: &TypeRun,
    glyph: &LayoutGlyph,
) -> Option<(ab_glyph::Outline, f32)> {
    let style = run.character_style(glyph.cluster);
    let mut face_run = run.clone();
    face_run.font = style.font.unwrap_or_else(|| run.font.clone());
    let bytes = resolve_path(&face_run).and_then(|p| font_bytes(&p))?;
    let font = super::variations::outline_face(&bytes, &super::variations::at(run, glyph.cluster))?;
    let outline = font.outline(GlyphId(glyph.id))?;
    let scale = style.px.unwrap_or(run.px).max(1.) / font.units_per_em().unwrap_or(1000.);
    Some((outline, scale))
}

/// Trace a glyph in the run's local type space.
/// Args: text run and positioned glyph. Returns contours before the optional run matrix.
pub fn glyph_contours(run: &TypeRun, glyph: &LayoutGlyph) -> Vec<Vec<Pt>> {
    if run.inlines.iter().any(|item| item.at == glyph.cluster) {
        return Vec::new();
    }
    let Some((outline, scale)) = glyph_outline(run, glyph) else {
        return Vec::new();
    };
    let curves = map_curves(&outline.curves, 0., 0., scale);
    let [a, b, c, d, _, _] = run.transform.unwrap_or([1., 0., 0., 1., 0., 0.]);
    let stretch = ((a * glyph.hscale).powi(2)
        + (b * glyph.hscale).powi(2)
        + (c * glyph.vscale).powi(2)
        + (d * glyph.vscale).powi(2))
    .sqrt()
    .max(1.);
    let flat = flatten_outline(&curves, 1. / (64. * stretch));
    if glyph.turn == 0 {
        return flat
            .into_iter()
            .map(|contour| {
                contour
                    .into_iter()
                    .map(|p| {
                        Pt::new(
                            run.origin.x + glyph.x + p.x * glyph.hscale,
                            run.origin.y + glyph.y + p.y * glyph.vscale,
                        )
                    })
                    .collect()
            })
            .collect();
    }
    let mut contours: Vec<Vec<Pt>> = flat
        .into_iter()
        .map(|contour| {
            contour
                .into_iter()
                .map(|p| Pt::new(p.x * glyph.hscale, p.y * glyph.vscale))
                .collect()
        })
        .collect();
    let center = outline_center(&contours);
    if glyph.turn == 2 {
        for point in contours.iter_mut().flatten() {
            *point = turn_clockwise(*point, center);
        }
    }
    let center = outline_center(&contours);
    let delta = Pt::new(run.origin.x + glyph.x, run.origin.y + glyph.y) - center;
    for point in contours.iter_mut().flatten() {
        *point += delta;
    }
    contours
}

/// Centre of flattened ink. An empty outline stays at the origin.
/// Args: contours. Returns the midpoint of their bounds.
fn outline_center(contours: &[Vec<Pt>]) -> Pt {
    let mut min = Pt::new(f32::MAX, f32::MAX);
    let mut max = Pt::new(f32::MIN, f32::MIN);
    let mut count = 0usize;
    for point in contours.iter().flatten() {
        min.x = min.x.min(point.x);
        min.y = min.y.min(point.y);
        max.x = max.x.max(point.x);
        max.y = max.y.max(point.y);
        count += 1;
    }
    if count == 0 {
        return Pt::ZERO;
    }
    Pt::new((min.x + max.x) * 0.5, (min.y + max.y) * 0.5)
}

/// Centre of a glyph's upright ink, before a vertical column moves it.
/// Args: text run and positioned glyph. Returns that centre in glyph space, or the origin when the glyph has no ink.
pub(super) fn upright_center(run: &TypeRun, glyph: &LayoutGlyph) -> Pt {
    let Some((outline, scale)) = glyph_outline(run, glyph) else {
        return Pt::ZERO;
    };
    let curves = map_curves(&outline.curves, 0., 0., scale);
    let [a, b, c, d, _, _] = run.transform.unwrap_or([1., 0., 0., 1., 0., 0.]);
    let stretch = ((a * glyph.hscale).powi(2)
        + (b * glyph.hscale).powi(2)
        + (c * glyph.vscale).powi(2)
        + (d * glyph.vscale).powi(2))
    .sqrt()
    .max(1.);
    let contours: Vec<Vec<Pt>> = flatten_outline(&curves, 1. / (64. * stretch))
        .into_iter()
        .map(|contour| {
            contour
                .into_iter()
                .map(|point| Pt::new(point.x * glyph.hscale, point.y * glyph.vscale))
                .collect()
        })
        .collect();
    outline_center(&contours)
}

/// Turn one document point a quarter turn clockwise around `center`.
/// Args: point and pivot. Returns the turned point. Y grows downward.
pub(super) fn turn_clockwise(point: Pt, center: Pt) -> Pt {
    let delta = point - center;
    Pt::new(center.x - delta.y, center.y + delta.x)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(content: &str) -> TypeRun {
        TypeRun {
            content: content.into(),
            px: 24.,
            font: "/usr/share/fonts/liberation/LiberationSans-Regular.ttf".into(),
            ..Default::default()
        }
    }
    #[test]
    fn justification_limits_and_last_lines() {
        let mut r = run("alpha beta gamma delta epsilon zeta eta theta");
        r.wrap_width = Some(200.);
        r.update_paragraphs(0, r.content.chars().count(), |p| {
            p.align = TextAlign::Justify {
                last: LastLine::Start,
            };
            p.word_spacing = [80., 100., 300.];
            p.letter_spacing = [0., 0., 20.];
        });
        let lines = compose(&r);
        assert!(lines.len() > 1);
        for line in lines.iter().filter(|l| !l.last) {
            assert!((line.width - 200.).abs() < 0.5);
        }
        assert!(lines.last().unwrap().width < 200.);
        r.paragraphs[0].align = TextAlign::Justify {
            last: LastLine::Justify,
        };
        r.paragraphs[0].letter_spacing[2] = 100.;
        assert!((compose(&r).last().unwrap().width - 200.).abs() < 0.5);
        r.paragraphs[0].word_spacing = [100., 100., 100.];
        r.paragraphs[0].letter_spacing = [0., 0., 0.];
        assert!(compose(&r).iter().any(|l| l.width < 199. && l.offset == 0.));
    }
    #[test]
    fn point_alignment_and_per_paragraph_carets() {
        let mut r = run("one two three\nfour five six");
        r.align = TextAlign::Center;
        assert!(compose(&r)[0].offset < 0.);
        r.wrap_width = Some(210.);
        r.update_paragraphs(0, 4, |p| p.align = TextAlign::End);
        r.update_paragraphs(14, 20, |p| p.align = TextAlign::Start);
        assert!(compose(&r)[0].offset > 0.);
        assert_eq!(compose(&r)[1].offset, 0.);
        for line in compose(&r).iter() {
            for (i, x) in &line.carets {
                assert_eq!(
                    hit_char(&r, Pt::new(r.origin.x + x, r.origin.y + line.baseline)),
                    *i
                );
            }
        }
    }
    #[test]
    fn unicode_modes_graphemes_and_no_break() {
        let mut r = run("abcde\u{301}fghijkl");
        r.wrap_width = Some(30.);
        assert_eq!(compose(&r).len(), 1);
        r.update_paragraphs(0, 0, |p| p.overflow_wrap = true);
        for l in compose(&r).iter() {
            assert!(!l.text.starts_with('\u{301}'));
        }
        assert!(compose(&r).len() > 1);
        r.set_character_style(0, r.content.chars().count(), |s| s.no_break = true);
        assert_eq!(compose(&r).len(), 1);
        r.spans.clear();
        r.paragraphs[0].break_mode = BreakMode::KeepAll;
        assert_eq!(compose(&r).len(), 1);
    }
    #[test]
    fn soft_hyphens_only_render_at_break() {
        let mut r = run("discre\u{ad}tionary");
        let plain = run("discretionary");
        assert!((measure(&r).0 - measure(&plain).0).abs() < 0.01);
        r.wrap_width = Some(measure(&run("discre-")).0 + 0.1);
        assert!(compose(&r).len() > 1);
        assert_eq!(compose(&r)[0].glyphs.len(), 7);
    }
    #[test]
    fn paragraph_edit_roundtrip() {
        let mut r = run("first\nsecond");
        r.update_paragraphs(6, 12, |p| p.align = TextAlign::End);
        r.set_character_style(6, 12, |s| s.no_break = true);
        r.replace_text(0, 0, "new\n", None);
        assert_eq!(paragraph_style(&r, 10).align, TextAlign::End);
        assert!(r.character_style(11).no_break);
        r.replace_text(0, 4, "", None);
        assert_eq!(paragraph_style(&r, 6).align, TextAlign::End);
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<TypeRun>(&json).unwrap(), r);
    }
}

#[cfg(test)]
mod stretch_tests {
    use super::*;
    #[test]
    fn dictionary_hyphenation_reduces_word_space_stretch() {
        let text = "Typography and composition establish the rhythm of communication. Beautiful paragraphs balance the distribution of information with comfortable reading. Hyphenation distributes complicated terminology across available lines and improves consistency between neighboring words. Designers refine proportions and relationships while preserving the integrity of individual characters.";
        let mut sample = TypeRun {
            font: crate::test_support::ebgaramond_font().into(),
            content: text.into(),
            px: 24.,
            wrap_width: Some(320.),
            ..Default::default()
        };
        sample.update_paragraphs(0, text.chars().count(), |p| {
            p.align = TextAlign::Justify {
                last: LastLine::Start,
            };
            p.word_spacing = [80., 100., 1000.];
            p.hyphen = Some(crate::geom::HyphenSettings {
                capitalized: true,
                last_word: true,
                ..Default::default()
            });
        });
        fn metric(run: &TypeRun) -> (f32, f32) {
            let base = TypeRun {
                content: "x x".into(),
                wrap_width: None,
                paragraphs: vec![],
                ..run.clone()
            };
            let space = compose(&base)[0]
                .glyphs
                .iter()
                .find(|g| g.is_space)
                .unwrap()
                .advance;
            let lines = compose(run);
            let values: Vec<_> = lines
                .iter()
                .filter(|l| !l.last)
                .flat_map(|l| {
                    l.glyphs
                        .iter()
                        .take_while(|g| g.x < l.width)
                        .filter(|g| g.is_space)
                        .map(|g| g.advance / space)
                })
                .collect();
            (
                values.iter().sum::<f32>() / values.len().max(1) as f32,
                values.into_iter().fold(0., f32::max),
            )
        }
        let off = metric(&sample);
        sample.paragraphs[0].hyphenate = true;
        let on = metric(&sample);
        eprintln!("justification stretch: off={off:?}, on={on:?}");
        assert!(on.0 < off.0 && on.1 < off.1);
    }
}

#[cfg(test)]
mod migration_regressions {
    use super::*;
    use crate::document::{Document, Shape, Style};
    use crate::geom::{Geom, RuntRule};
    #[test]
    fn new_wrap_semantics_roundtrip_and_legacy_point_stays_plain() {
        for width in [None, Some(20.)] {
            let mut document = Document::new("Roundtrip", 400., 400., 96.);
            let run = TypeRun {
                content: "unbreakableword".into(),
                px: 24.,
                wrap_width: width,
                ..Default::default()
            };
            document.layers[1]
                .kind
                .shapes_mut()
                .unwrap()
                .push(Shape::new(Geom::Text(run.clone()), Style::default()));
            let json = crate::project::encode(&document).unwrap();
            assert!(json.contains(if width.is_some() {
                "\"version\":8"
            } else {
                "\"version\":5"
            }));
            let loaded = crate::project::decode(&json).unwrap();
            let Geom::Text(restored) = &loaded.layers[1].kind.shapes().unwrap()[0].geom else {
                panic!()
            };
            assert!(restored.paragraphs.is_empty());
            assert_eq!(compose(&run).len(), compose(restored).len());
            let legacy = json
                .replace("\"version\":8", "\"version\":7")
                .replace("\"version\":5", "\"version\":7");
            let loaded = crate::project::decode(&legacy).unwrap();
            let Geom::Text(restored) = &loaded.layers[1].kind.shapes().unwrap()[0].geom else {
                panic!()
            };
            assert_eq!(!restored.paragraphs.is_empty(), width.is_some());
            if width.is_some() {
                assert!(restored.paragraphs[0].overflow_wrap);
            }
        }
    }
    #[test]
    fn trailing_discretionary_hyphen_is_invisible_without_break() {
        let run = TypeRun {
            content: "word\u{ad}".into(),
            wrap_width: Some(500.),
            ..Default::default()
        };
        assert_eq!(compose(&run).len(), 1);
        assert!(!compose(&run)[0].hyphenated);
        let plain = TypeRun {
            content: "word".into(),
            ..run.clone()
        };
        assert!((measure(&run).0 - measure(&plain).0).abs() < 0.01);
        assert_eq!(glyph_count(&run), glyph_count(&plain));
    }
    #[test]
    fn runt_rebalancing_preserves_no_break_ranges() {
        let mut run = TypeRun {
            content: "one two three four".into(),
            px: 24.,
            ..Default::default()
        };
        run.wrap_width = Some(
            measure(&TypeRun {
                content: "one two three".into(),
                ..run.clone()
            })
            .0,
        );
        run.set_character_style(4, 13, |s| s.no_break = true);
        run.update_paragraphs(0, 0, |p| p.runt = Some(RuntRule::default()));
        assert!(
            compose(&run)
                .iter()
                .all(|line| line.start <= 4 || line.start >= 13)
        );
    }
}

#[cfg(test)]
mod word_mode_tests {
    use super::*;
    #[test]
    fn word_mode_keeps_katakana_words_but_anywhere_is_explicit() {
        let mut run = TypeRun {
            content: "カタカナ".into(),
            font: crate::test_support::ebgaramond_font().into(),
            px: 30.,
            wrap_width: Some(25.),
            ..Default::default()
        };
        assert!(
            compose(&run).len() > 1,
            "Normal honors UAX14 opportunities inside Katakana"
        );
        run.update_paragraphs(0, 4, |p| p.break_mode = BreakMode::Word);
        assert_eq!(compose(&run).len(), 1, "Word mode retains the Unicode word");
        run.update_paragraphs(0, 4, |p| p.overflow_wrap = true);
        assert!(
            compose(&run).len() > 1,
            "Anywhere explicitly permits long-word breaks"
        );
        run.content = "inter\u{ad}national".into();
        run.wrap_width = Some(80.);
        run.update_paragraphs(0, run.content.chars().count(), |p| p.overflow_wrap = false);
        assert!(
            compose(&run).iter().any(|l| l.hyphenated),
            "Explicit discretionary hyphens remain honored"
        );
        run.content = "カタカナ".into();
        run.wrap_width = None;
        let word_width = compose(&run)[0].width;
        run.content.push_str(" a");
        run.wrap_width = Some(word_width + 0.5);
        run.update_paragraphs(0, 6, |p| p.runt = Some(Default::default()));
        let lines = compose(&run);
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].text.starts_with("カタカナ"),
            "Runt adjustment must move whole Unicode words"
        );
    }
}

#[cfg(test)]
mod review_regressions {
    use super::*;
    fn run(text: &str) -> TypeRun {
        TypeRun {
            content: text.into(),
            font: crate::test_support::ebgaramond_font().into(),
            px: 24.,
            ..Default::default()
        }
    }
    #[test]
    fn last_word_hyphenation_ignores_trailing_punctuation_and_whitespace() {
        for suffix in ["", ".", ",  ", "!\u{2003}", "’)"] {
            let mut sample = run(&format!("communication{suffix}"));
            sample.wrap_width = Some(measure(&run("communi-")).0 + 0.1);
            sample.update_paragraphs(0, 0, |p| {
                p.hyphenate = true;
                p.hyphen = Some(crate::geom::HyphenSettings {
                    last_word: false,
                    ..Default::default()
                });
            });
            assert!(
                compose(&sample).iter().all(|line| !line.hyphenated),
                "last word unexpectedly hyphenated: {suffix:?}"
            );
            sample.paragraphs[0].hyphen.as_mut().unwrap().last_word = true;
            assert!(
                compose(&sample).iter().any(|line| line.hyphenated),
                "fixture must offer dictionary hyphens: {suffix:?}"
            );
        }
        let mut sample = run("communication follows.");
        sample.wrap_width = Some(measure(&run("communi-")).0 + 0.1);
        sample.update_paragraphs(0, 0, |p| {
            p.hyphenate = true;
            p.hyphen = Some(crate::geom::HyphenSettings {
                last_word: false,
                ..Default::default()
            });
        });
        assert!(
            compose(&sample)[0].hyphenated,
            "earlier words remain eligible"
        );
    }
    #[test]
    fn runt_repair_continues_until_both_configured_thresholds_are_satisfied() {
        let mut sample = run("a b c d e f g h i j");
        sample.wrap_width = Some(measure(&run("a b c d e f g h")).0 + 0.1);
        sample.update_paragraphs(0, 0, |p| {
            p.runt = Some(crate::geom::RuntRule {
                words: 3,
                characters: 7,
            })
        });
        let lines = compose(&sample);
        let last = &lines.last().unwrap().text;
        assert!(
            last.unicode_words().count() > 3 && last.trim().chars().count() >= 7,
            "runt remains after first fitting split: {last:?}"
        );
        assert!(
            lines
                .iter()
                .all(|line| line.width <= sample.wrap_width.unwrap() + 0.01)
        );
    }
}
