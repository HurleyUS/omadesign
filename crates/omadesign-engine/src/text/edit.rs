//! Character-indexed edits preserve paragraph styles and normalized range overrides.
use crate::geom::{CharSpan, ParagraphStyle, TypeRun};

/// Replace characters without changing paragraph breaks.
/// Args: original character range and replacement. The first replaced character supplies its style.
#[doc(hidden)]
pub struct CharacterRewrite {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl TypeRun {
    /// Apply ordered character rewrites in one content/style pass.
    /// Args: disjoint, nonempty original ranges without paragraph breaks. Returns whether text changed, or an error before mutation.
    #[doc(hidden)]
    pub fn rewrite_characters(&mut self, edits: &[CharacterRewrite]) -> Result<bool, String> {
        self.rewrite_ranges(edits, false)
    }

    /// Replace ordered text ranges, retaining character and paragraph ownership.
    /// Args: disjoint nonempty original ranges and literal replacements. Returns changed status or a pre-mutation error.
    #[doc(hidden)]
    pub fn rewrite_text_ranges(&mut self, edits: &[CharacterRewrite]) -> Result<bool, String> {
        self.rewrite_ranges(edits, true)
    }

    fn rewrite_ranges(
        &mut self,
        edits: &[CharacterRewrite],
        paragraph_edits: bool,
    ) -> Result<bool, String> {
        if edits.is_empty() {
            return Ok(false);
        }
        let bytes: Vec<_> = self
            .content
            .char_indices()
            .map(|(at, _)| at)
            .chain(std::iter::once(self.content.len()))
            .collect();
        let count = bytes.len() - 1;
        let mut previous = 0;
        let mut size = self.content.len();
        let mut mapped = Vec::with_capacity(edits.len());
        let mut written = 0usize;
        for edit in edits {
            if edit.start < previous || edit.start >= edit.end || edit.end > count {
                return Err(
                    "Text rewrite ranges must be ordered, disjoint and inside the text".into(),
                );
            }
            if !paragraph_edits
                && (self.content[bytes[edit.start]..bytes[edit.end]].contains('\n')
                    || edit.text.contains('\n'))
            {
                return Err("Character rewrites cannot replace paragraph breaks".into());
            }
            size = size
                .checked_sub(bytes[edit.end] - bytes[edit.start])
                .and_then(|n| n.checked_add(edit.text.len()))
                .ok_or("Text rewrite is too large")?;
            let start = written
                .checked_add(edit.start - previous)
                .ok_or("Text rewrite is too large")?;
            written = start
                .checked_add(edit.text.chars().count())
                .ok_or("Text rewrite is too large")?;
            mapped.push((edit.start, edit.end, start, written));
            previous = edit.end;
        }
        let mut content = String::new();
        content
            .try_reserve_exact(size)
            .map_err(|_| "Not enough memory to rewrite text")?;
        let mut cursor = 0;
        for edit in edits {
            content.push_str(&self.content[cursor..bytes[edit.start]]);
            content.push_str(&edit.text);
            cursor = bytes[edit.end];
        }
        content.push_str(&self.content[cursor..]);
        if content == self.content {
            return Ok(false);
        }
        let position = |at: usize| {
            let next = mapped.partition_point(|&(_, end, _, _)| end <= at);
            if let Some(&(start, _, a, b)) = mapped.get(next)
                && at >= start
            {
                return if at == start { a } else { b };
            }
            if let Some(&(_, old, _, new)) = next.checked_sub(1).and_then(|i| mapped.get(i)) {
                new + at - old
            } else {
                at
            }
        };
        if self.paragraphs.iter().any(|p| p.start > count)
            || self.manual_kern.keys().any(|&at| at > count)
        {
            return Err("Text has paragraph or kerning metadata outside its contents".into());
        }
        let spans = self
            .character_style_runs(0, count)
            .into_iter()
            .map(|mut span| {
                span.start = position(span.start);
                span.end = position(span.end);
                span
            })
            .collect();
        let paragraphs = if paragraph_edits {
            let old_starts: Vec<_> = std::iter::once(0)
                .chain(
                    self.content
                        .chars()
                        .enumerate()
                        .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
                )
                .collect();
            let explicit: std::collections::BTreeMap<_, _> =
                self.paragraphs.iter().map(|p| (p.start, p)).collect();
            let mut current = 0;
            std::iter::once(0)
                .chain(
                    content
                        .chars()
                        .enumerate()
                        .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
                )
                .filter_map(|at| {
                    while current < mapped.len() && mapped[current].3 <= at {
                        current += 1;
                    }
                    let old = if let Some(&(start, _, a, b)) = mapped
                        .get(current)
                        .filter(|&&(_, _, a, b)| a <= at && at < b)
                    {
                        let _ = (a, b);
                        start
                    } else if current > 0 {
                        let (_, end, _, b) = mapped[current - 1];
                        end + at - b
                    } else {
                        at
                    };
                    let start =
                        old_starts[old_starts.partition_point(|&i| i <= old).saturating_sub(1)];
                    let mut style =
                        explicit
                            .get(&start)
                            .map(|p| (*p).clone())
                            .unwrap_or(ParagraphStyle {
                                start,
                                align: self.align,
                                ..Default::default()
                            });
                    style.start = at;
                    (style
                        != ParagraphStyle {
                            start: at,
                            align: self.align,
                            ..Default::default()
                        })
                    .then_some(style)
                })
                .collect()
        } else {
            self.paragraphs
                .iter()
                .map(|p| ParagraphStyle {
                    start: position(p.start),
                    ..p.clone()
                })
                .collect()
        };
        let kern = self
            .manual_kern
            .iter()
            .filter_map(|(&at, &value)| {
                let i = mapped.partition_point(|&(_, end, _, _)| end < at);
                if mapped.get(i).is_some_and(|&(start, _, _, _)| start <= at) {
                    return None;
                }
                Some((position(at), value))
            })
            .collect();
        if let Some(svg) = &mut self.svg_text {
            for edit in edits.iter().rev() {
                svg.replace_range(edit.start, edit.end, edit.text.chars().count());
            }
        }
        self.content = content;
        self.assign_character_spans(spans);
        self.paragraphs = paragraphs;
        self.manual_kern = kern;
        super::inline::shift_rewrites(&mut self.inlines, &mapped, position);
        self.layout = None;
        Ok(true)
    }
    pub fn character_style(&self, index: usize) -> CharSpan {
        let mut style = self
            .spans
            .iter()
            .find(|s| s.start <= index && index < s.end)
            .cloned()
            .unwrap_or_default();
        if self.svg_text.is_some()
            && let Some(layout) = super::svg_type::layout(self)
            && let Some((_, source)) = layout.styles.iter().find(|(at, _)| *at == index)
        {
            if style.font.is_none() {
                style.font = source.font.clone();
            }
            if style.px.is_none() {
                style.px = source.px;
            }
            if style.fill.is_none() {
                style.fill = source.fill.clone();
            }
            if style.tracking.is_none() {
                style.tracking = source.tracking;
            }
            if style.kerning.is_none() {
                style.kerning = source.kerning;
            }
            if style.baseline_shift.is_none() {
                style.baseline_shift = source.baseline_shift;
            }
            if style.hscale.is_none() {
                style.hscale = source.hscale;
            }
            if style.vscale.is_none() {
                style.vscale = source.vscale;
            }
            if style.leading.is_none() && self.leading <= 0.5 {
                style.leading = source.leading;
            }
        }
        style.start = 0;
        if style.leading.is_none() {
            style.leading = super::svg_type::leading(self, index);
        }
        style.end = 0;
        style
    }
    /// Inherit authored SVG styles without freezing a computed fallback onto newly typed text.
    /// Args: logical character index. Returns the native override or ordinary native text style.
    #[doc(hidden)]
    pub fn typing_style(&self, index: usize) -> CharSpan {
        if self.svg_text.is_none() {
            return self.character_style(index);
        }
        let mut style = self
            .spans
            .iter()
            .find(|s| s.start <= index && index < s.end)
            .cloned()
            .unwrap_or_default();
        style.start = 0;
        style.end = 0;
        style
    }
    /// Normalized, complete style intervals, including inherited gaps. The number
    /// of intervals follows style changes rather than the number of characters.
    pub fn character_style_runs(&self, start: usize, end: usize) -> Vec<CharSpan> {
        let mut result = Vec::new();
        let mut cursor = start;
        for span in &self.spans {
            let a = span.start.max(cursor);
            let b = span.end.min(end);
            if a >= b {
                continue;
            }
            if cursor < a {
                result.push(CharSpan {
                    start: cursor,
                    end: a,
                    ..Default::default()
                });
            }
            result.push(CharSpan {
                start: a,
                end: b,
                ..span.clone()
            });
            cursor = b;
            if cursor == end {
                break;
            }
        }
        if cursor < end {
            result.push(CharSpan {
                start: cursor,
                end,
                ..Default::default()
            });
        }
        result
    }
    pub fn set_character_style(
        &mut self,
        start: usize,
        end: usize,
        mut update: impl FnMut(&mut CharSpan),
    ) {
        let count = self.content.chars().count();
        let start = start.min(count);
        let end = end.max(start).min(count);
        let mut changed = self.character_style_runs(start, end);
        for span in &mut changed {
            let (a, b) = (span.start, span.end);
            span.start = 0;
            span.end = 0;
            update(span);
            span.start = a;
            span.end = b;
        }
        self.replace_character_styles(start, end, changed);
    }
    /// Replace all overrides in one interval in a single pass. Incoming span
    /// coordinates are absolute, ordered, and may leave inherited gaps.
    pub fn replace_character_styles(&mut self, start: usize, end: usize, spans: Vec<CharSpan>) {
        let mut result = Vec::with_capacity(self.spans.len() + spans.len() + 2);
        for span in &self.spans {
            if span.start < start {
                let mut before = span.clone();
                before.end = before.end.min(start);
                result.push(before);
            }
        }
        result.extend(spans);
        for span in &self.spans {
            if span.end > end {
                let mut after = span.clone();
                after.start = after.start.max(end);
                result.push(after);
            }
        }
        self.assign_character_spans(result);
    }
    fn assign_character_spans(&mut self, spans: Vec<CharSpan>) {
        self.spans.clear();
        for mut span in spans {
            let (start, end) = (span.start, span.end);
            if start >= end {
                continue;
            }
            span.start = 0;
            span.end = 0;
            if span == CharSpan::default() {
                continue;
            }
            if let Some(last) = self.spans.last_mut() {
                let mut previous = last.clone();
                previous.start = 0;
                previous.end = 0;
                if last.end == start && previous == span {
                    last.end = end;
                    continue;
                }
            }
            self.spans.push(CharSpan { start, end, ..span });
        }
    }
    pub fn replace_text(
        &mut self,
        start: usize,
        end: usize,
        text: &str,
        pending: Option<CharSpan>,
    ) {
        let count = self.content.chars().count();
        let start = start.min(count);
        let end = end.max(start).min(count);
        let mut chars = self.character_style_runs(0, start);
        // Resolve paragraph styles at paragraph boundaries once. Calling the
        // prefix-scanning paragraph_style for every character is quadratic for
        // long clipboard text, even when it has only one paragraph.
        let old_starts: Vec<_> = std::iter::once(0)
            .chain(
                self.content
                    .chars()
                    .enumerate()
                    .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
            )
            .collect();
        let explicit: std::collections::BTreeMap<_, _> = self
            .paragraphs
            .iter()
            .map(|p| (p.start, p.clone()))
            .collect();
        let old_style = |index: usize| {
            let at = old_starts[old_starts
                .partition_point(|at| *at <= index)
                .saturating_sub(1)];
            explicit.get(&at).cloned().unwrap_or(ParagraphStyle {
                start: at,
                align: self.align,
                ..Default::default()
            })
        };
        let inserted_paragraph = old_style(start);
        let paragraph_styles: Vec<_> = old_starts.iter().map(|&at| old_style(at)).collect();
        let inherited = pending.unwrap_or_else(|| self.typing_style(start.saturating_sub(1)));
        let n = text.chars().count();
        if n > 0 {
            chars.push(CharSpan {
                start,
                end: start + n,
                ..inherited
            });
        }
        chars.extend(
            self.character_style_runs(end, count)
                .into_iter()
                .map(|mut span| {
                    span.start = span.start - (end - start) + n;
                    span.end = span.end - (end - start) + n;
                    span
                }),
        );
        let a = super::char_to_byte(&self.content, start);
        let b = super::char_to_byte(&self.content, end);
        if let Some(svg) = &mut self.svg_text {
            svg.replace_range(start, end, n);
        }
        self.manual_kern = std::mem::take(&mut self.manual_kern)
            .into_iter()
            .filter_map(|(at, value)| {
                if start < end && at >= start && at <= end {
                    None
                } else {
                    Some((
                        if at >= end {
                            at - (end - start) + n
                        } else {
                            at
                        },
                        value,
                    ))
                }
            })
            .filter(|(at, _)| *at > 0)
            .collect();
        self.content.replace_range(a..b, text);
        self.assign_character_spans(chars);
        self.paragraphs.clear();
        let starts = std::iter::once(0).chain(
            self.content
                .chars()
                .enumerate()
                .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
        );
        for at in starts {
            let mut p = if at >= start && at < start + n {
                inserted_paragraph.clone()
            } else {
                let old_at = if at < start {
                    at
                } else {
                    at - n + (end - start)
                };
                paragraph_styles[old_starts
                    .partition_point(|&at| at <= old_at)
                    .saturating_sub(1)]
                .clone()
            };
            p.start = at;
            if p != (ParagraphStyle {
                start: at,
                align: self.align,
                ..Default::default()
            }) {
                self.paragraphs.push(p);
            }
        }
        super::inline::shift_replacement(&mut self.inlines, start, end, n);
    }
    /// Font size already follows the vertical scale. Apply the remaining
    /// horizontal ratio to glyph widths and explicit em spacing. Inherited
    /// tracking stays unset because run-level pixel tracking is scaled separately.
    pub fn scale_character_widths(&mut self, ratio: f32) {
        self.set_character_style(0, self.content.chars().count(), |span| {
            span.hscale = Some(span.hscale.unwrap_or(100.) * ratio);
            if let Some(tracking) = &mut span.tracking {
                *tracking *= ratio;
            }
        });
        for amount in self.manual_kern.values_mut() {
            *amount *= ratio;
        }
    }
    pub fn scale_character_metrics(&mut self, ratio: f32) {
        for span in &mut self.spans {
            if let Some(px) = &mut span.px {
                *px *= ratio.abs();
            }
            if let Some(crate::geom::Leading::Fixed(value)) = &mut span.leading {
                *value *= ratio.abs();
            }
            if let Some(shift) = &mut span.baseline_shift {
                *shift *= ratio;
            }
        }
    }
    pub fn update_paragraphs(
        &mut self,
        start: usize,
        end: usize,
        mut update: impl FnMut(&mut ParagraphStyle),
    ) {
        let starts: Vec<_> = std::iter::once(0)
            .chain(
                self.content
                    .chars()
                    .enumerate()
                    .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
            )
            .collect();
        let first = super::paragraph_style(self, start).start;
        for at in starts
            .into_iter()
            .filter(|at| *at >= first && (*at < end || *at == first))
        {
            let mut p = super::paragraph_style(self, at);
            update(&mut p);
            if let Some(old) = self.paragraphs.iter_mut().find(|p| p.start == at) {
                *old = p;
            } else {
                self.paragraphs.push(p);
            }
        }
        self.paragraphs.sort_by_key(|p| p.start);
    }
}

#[cfg(test)]
mod interval_tests {
    use super::*;
    #[test]
    fn batch_edits_preserve_paragraph_styles_across_unicode_and_newlines() {
        for (start, end, insert) in [
            (0, 0, "é\n"),
            (2, 7, "🦊\nx"),
            (3, 9, ""),
            (0, 11, ""),
            (11, 11, "\nZ"),
        ] {
            let mut run = TypeRun {
                content: "ab\ncédé\nxyz".into(),
                ..Default::default()
            };
            run.update_paragraphs(3, 8, |p| p.align = crate::geom::TextAlign::Center);
            run.update_paragraphs(8, 11, |p| p.overflow_wrap = true);
            let count = run.content.chars().count();
            let start = start.min(count);
            let end = end.min(count);
            let mut expected: Vec<_> = (0..=count)
                .map(|i| crate::text::paragraph_style(&run, i))
                .collect();
            let inherited = crate::text::paragraph_style(&run, start);
            expected.splice(
                start..end,
                std::iter::repeat_n(inherited, insert.chars().count()),
            );
            run.replace_text(start, end, insert, None);
            for at in std::iter::once(0).chain(
                run.content
                    .chars()
                    .enumerate()
                    .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
            ) {
                let mut want = expected[at].clone();
                want.start = at;
                assert_eq!(
                    crate::text::paragraph_style(&run, at),
                    want,
                    "{start}..{end} {insert:?} paragraph {at}"
                );
            }
        }
    }
}
