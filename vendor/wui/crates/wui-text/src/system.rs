use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use fontique::{
    Attributes, Blob, Collection, CollectionOptions, FontStyle, FontWeight, FontWidth, QueryFamily, QueryStatus,
    SourceCache,
};
use harfrust::{Buffer, Font, ShapeOptions, ShaperFont, font};
use unicode_segmentation::UnicodeSegmentation;
use wui_scene::Point;

use crate::face::Face;
use crate::line::{Glyph, ShapedLine, Stop};
use crate::paragraph::{Paragraph, ParagraphLine, Wrap, break_opportunities};

const INTER: &[u8] = include_bytes!("../assets/Inter.ttf");

/// Families tried, in this order, for characters the requested font does not have.
const FALLBACK_FAMILIES: &[&str] = &[
    "Menlo",
    "Apple Symbols",
    "Helvetica Neue",
    "PingFang SC",
    "Hiragino Sans",
    "Apple SD Gothic Neo",
    "Geeza Pro",
    "Arial Hebrew",
    "Kohinoor Devanagari",
    "Thonburi",
    "STIX Two Math",
    "Arial Unicode MS",
    "Segoe UI Symbol",
    "Noto Sans",
    "Noto Sans CJK SC",
    "Noto Sans Symbols 2",
    "DejaVu Sans",
];
const EMOJI_FAMILIES: &[&str] = &["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"];

/// Frames a cached line survives without being used.
const CACHE_FRAMES: u64 = 120;
/// Entries above which unused lines are dropped after one frame.
const CACHE_LIMIT: usize = 20_000;

/// Which font a piece of text uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum FontFamily {
    /// The interface font.
    #[default]
    Ui,
    /// The code font.
    Mono,
    /// An installed font by name.
    Named(Arc<str>),
}

/// How a piece of text looks, except for color.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// Font family.
    pub family: FontFamily,
    /// Font size in logical pixels.
    pub size: f32,
    /// Weight from 100 to 900.
    pub weight: u16,
    /// Whether the text is slanted.
    pub italic: bool,
    /// Distance between lines in logical pixels.
    pub line_height: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: FontFamily::Ui,
            size: 13.0,
            weight: 400,
            italic: false,
            line_height: 18.0,
        }
    }
}

/// A part of the text with a different weight or slant.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontSpan {
    /// Bytes the span covers.
    pub range: Range<usize>,
    /// Weight from 100 to 900.
    pub weight: u16,
    /// Whether the text is slanted.
    pub italic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FaceKey {
    family: FontFamily,
    weight: u16,
    italic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FaceId(usize);

struct Cached<T> {
    text: Box<str>,
    value: Rc<T>,
    used: u64,
}

/// Finds fonts and lays out text. One per UI thread.
pub struct TextSystem {
    collection: Collection,
    sources: SourceCache,
    faces: Vec<Face>,
    face_ids: HashMap<FaceKey, FaceId>,
    fallbacks: HashMap<(char, bool), Option<FaceId>>,
    ui_family: String,
    mono_family: String,
    lines: HashMap<u64, Cached<ShapedLine>>,
    paragraphs: HashMap<u64, Cached<Paragraph>>,
    frame: u64,
}

impl std::fmt::Debug for TextSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSystem")
            .field("faces", &self.faces.len())
            .field("cached_lines", &self.lines.len())
            .finish_non_exhaustive()
    }
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

fn usual_mono_family(collection: &mut Collection) -> &'static str {
    let candidates = [
        "Menlo",
        "Cascadia Mono",
        "Consolas",
        "DejaVu Sans Mono",
        "Noto Sans Mono",
    ];
    let mut candidates = candidates.into_iter();
    candidates
        .find(|name| collection.family_id(name).is_some())
        .unwrap_or("Menlo")
}

/// Reads `isFixedPitch` from the `post` table of an OpenType font or collection.
fn has_fixed_pitch(data: &[u8], index: u32) -> Option<bool> {
    let read_u32 = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let start = if data.starts_with(b"ttcf") {
        read_u32(12 + 4 * usize::try_from(index).ok()?)?
    } else {
        0
    };
    let start = usize::try_from(start).ok()?;
    let count = u16::from_be_bytes(data.get(start + 4..start + 6)?.try_into().ok()?);
    let mut records = (0..usize::from(count)).map(|record| start + 12 + 16 * record);
    let post = records.find(|record| data.get(*record..record + 4) == Some(b"post".as_slice()))?;
    let table = usize::try_from(read_u32(post + 8)?).ok()?;
    Some(read_u32(table + 12)? != 0)
}

impl TextSystem {
    /// Creates a text system with the bundled interface font and the fonts installed in the system.
    pub fn new() -> Self {
        let mut collection = Collection::new(CollectionOptions::default());
        collection.register_fonts(Blob::from(INTER.to_vec()), None);
        let mono_family = usual_mono_family(&mut collection);
        Self {
            collection,
            sources: SourceCache::default(),
            faces: Vec::new(),
            face_ids: HashMap::new(),
            fallbacks: HashMap::new(),
            ui_family: "Inter".to_owned(),
            mono_family: mono_family.to_owned(),
            lines: HashMap::new(),
            paragraphs: HashMap::new(),
            frame: 0,
        }
    }

    /// Makes fonts from a TTF, OTF or TTC file usable by name; returns the names of their families.
    ///
    /// In a browser no other fonts are installed than Inter and the ones added here.
    pub fn add_fonts(&mut self, data: Vec<u8>) -> Vec<String> {
        let added = self.collection.register_fonts(Blob::from(data), None);
        let names = added
            .iter()
            .filter_map(|(id, _)| self.collection.family_name(*id).map(str::to_owned));
        let names = names.collect();
        self.fallbacks.clear();
        self.lines.clear();
        self.paragraphs.clear();
        names
    }

    /// Changes the code font; returns whether a font with this name is installed.
    pub fn set_mono_family(&mut self, name: &str) -> bool {
        if self.collection.family_id(name).is_none() {
            return false;
        }
        name.clone_into(&mut self.mono_family);
        self.face_ids.retain(|key, _| key.family != FontFamily::Mono);
        self.lines.clear();
        self.paragraphs.clear();
        true
    }

    /// Goes back to the code font that comes with the system.
    pub fn reset_mono_family(&mut self) {
        let usual = usual_mono_family(&mut self.collection);
        if self.mono_family != usual {
            self.set_mono_family(usual);
        }
    }

    /// Name of the code font.
    pub fn mono_family(&self) -> &str {
        &self.mono_family
    }

    /// Names of all installed fonts, sorted.
    pub fn family_names(&mut self) -> Vec<String> {
        let mut names: Vec<String> = self.collection.family_names().map(str::to_owned).collect();
        names.sort_unstable();
        names
    }

    /// Names of installed fonts for code, in which all characters have the same width. Opens every font once.
    pub fn mono_family_names(&mut self) -> Vec<String> {
        let mut names = self.family_names();
        names.retain(|name| {
            // Names with a dot are parts of the system.
            let family = self.collection.family_by_name(name).filter(|_| !name.starts_with('.'));
            let font = family.as_ref().and_then(|family| family.default_font());
            font.is_some_and(|font| {
                let data = font.load(None);
                data.is_some_and(|data| {
                    let has_letters = font
                        .charmap_index()
                        .charmap(data.as_ref())
                        .is_some_and(|map| map.map('a').is_some());
                    has_letters && has_fixed_pitch(data.as_ref(), font.index()).unwrap_or(false)
                })
            })
        });
        names
    }

    /// Forgets text that has not been used for a while. Call once per frame.
    pub fn end_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        if self.lines.len() > CACHE_LIMIT || frame.is_multiple_of(CACHE_FRAMES) {
            let keep = if self.lines.len() > CACHE_LIMIT {
                1
            } else {
                CACHE_FRAMES
            };
            self.lines.retain(|_, entry| entry.used + keep >= frame);
        }
        if self.paragraphs.len() > CACHE_LIMIT || frame.is_multiple_of(CACHE_FRAMES) {
            let keep = if self.paragraphs.len() > CACHE_LIMIT {
                1
            } else {
                CACHE_FRAMES
            };
            self.paragraphs.retain(|_, entry| entry.used + keep >= frame);
        }
    }

    /// Shapes text without line breaks. Results are cached.
    pub fn shape(&mut self, text: &str, style: &TextStyle, spans: &[FontSpan]) -> Rc<ShapedLine> {
        let key = cache_key(text, style, spans, (None, Wrap::None));
        if let Some(entry) = self.lines.get_mut(&key)
            && &*entry.text == text
        {
            entry.used = self.frame;
            return Rc::clone(&entry.value);
        }
        let value = Rc::new(self.shape_uncached(text, style, spans));
        let entry = Cached {
            text: text.into(),
            value: Rc::clone(&value),
            used: self.frame,
        };
        self.lines.insert(key, entry);
        value
    }

    /// Lays out text that may contain line breaks. Results are cached.
    pub fn layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        spans: &[FontSpan],
        max_width: Option<f32>,
        wrap: Wrap,
    ) -> Rc<Paragraph> {
        let key = cache_key(text, style, spans, (max_width, wrap));
        if let Some(entry) = self.paragraphs.get_mut(&key)
            && &*entry.text == text
        {
            entry.used = self.frame;
            return Rc::clone(&entry.value);
        }
        let mut lines = Vec::new();
        let mut start = 0;
        for hard_line in text.split('\n') {
            let content = hard_line.strip_suffix('\r').unwrap_or(hard_line);
            self.break_line(content, start, style, spans, (max_width, wrap), &mut lines);
            start += hard_line.len() + 1;
        }
        let width = lines
            .iter()
            .map(|line: &ParagraphLine| line.line.width())
            .fold(0.0, f32::max);
        let value = Rc::new(Paragraph {
            lines,
            line_height: style.line_height,
            width,
        });
        let entry = Cached {
            text: text.into(),
            value: Rc::clone(&value),
            used: self.frame,
        };
        self.paragraphs.insert(key, entry);
        value
    }

    fn break_line(
        &mut self,
        text: &str,
        offset: usize,
        style: &TextStyle,
        spans: &[FontSpan],
        (max_width, wrap): (Option<f32>, Wrap),
        lines: &mut Vec<ParagraphLine>,
    ) {
        let mut push = |system: &mut Self, range: Range<usize>| {
            let local = clip_spans(spans, offset + range.start..offset + range.end);
            let line = system.shape(&text[range.clone()], style, &local);
            let visible = text[range.clone()].trim_end_matches(' ').len();
            lines.push(ParagraphLine {
                visible_width: if visible == range.len() {
                    line.width()
                } else {
                    line.x_for_index(visible)
                },
                line,
                range: offset + range.start..offset + range.end,
            });
        };
        let full = self.shape(text, style, &clip_spans(spans, offset..offset + text.len()));
        // Rounding in layout must not turn text that fits exactly into two lines.
        let Some(limit) = max_width
            .map(|width| width + 0.5)
            .filter(|limit| full.width() > *limit && wrap != Wrap::None)
        else {
            push(self, 0..text.len());
            return;
        };
        if wrap == Wrap::Ellipsis {
            let mark = self.shape("…", style, &[]).width();
            let end = full.stops.partition_point(|stop| stop.x + mark <= limit);
            let end = end.checked_sub(1).and_then(|stop| full.stops.get(stop));
            let mut shortened = text[..end.map_or(0, |stop| stop.index)].trim_end().to_owned();
            shortened.push('…');
            let line = self.shape(&shortened, style, &[]);
            lines.push(ParagraphLine {
                visible_width: line.width(),
                line,
                range: offset..offset + text.len(),
            });
            return;
        }
        let breaks = break_opportunities(text);
        let mut start = 0;
        while start < text.len() {
            let left = full.x_for_index(start);
            if full.width() - left <= limit {
                break;
            }
            // Trailing spaces may hang over the edge.
            let fits = |end: usize| full.x_for_index(start + text[start..end].trim_end().len()) - left <= limit;
            let word = breaks
                .iter()
                .copied()
                .take_while(|end| *end <= start || fits(*end))
                .last();
            let end = word.filter(|end| *end > start).unwrap_or_else(|| {
                // The word alone is too wide, so break it at the last character that fits.
                let mut candidates = full.stops.iter().map(|stop| stop.index).filter(|index| *index > start);
                let first = candidates.next().unwrap_or(text.len());
                candidates.take_while(|end| fits(*end)).last().unwrap_or(first)
            });
            push(self, start..end);
            start = end;
        }
        if start < text.len() || text.is_empty() {
            push(self, start..text.len());
        }
    }

    fn shape_uncached(&mut self, text: &str, style: &TextStyle, spans: &[FontSpan]) -> ShapedLine {
        let mut line = ShapedLine {
            font_size: style.size,
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
            glyphs: Vec::with_capacity(text.len()),
            stops: Vec::with_capacity(text.len() + 1),
        };
        let mut start = 0;
        let mut boundaries: Vec<usize> = spans
            .iter()
            .flat_map(|span| [span.range.start, span.range.end])
            .collect();
        boundaries.push(text.len());
        boundaries.sort_unstable();
        for end in boundaries {
            if end <= start || !text.is_char_boundary(end) {
                continue;
            }
            let span = spans.iter().find(|span| span.range.contains(&start));
            let (weight, italic) = span.map_or((style.weight, style.italic), |span| (span.weight, span.italic));
            let face = self.face(&FaceKey {
                family: style.family.clone(),
                weight,
                italic,
            });
            self.shape_span(text, start..end, face, &mut line);
            start = end;
        }
        let base = self.face(&FaceKey {
            family: style.family.clone(),
            weight: style.weight,
            italic: style.italic,
        });
        let metrics = self.faces[base.0].metrics;
        line.ascent = metrics.ascent * style.size;
        line.descent = metrics.descent * style.size;
        line.stops.push(Stop {
            index: text.len(),
            x: line.width,
        });
        line.stops.sort_by_key(|stop| stop.index);
        line
    }

    /// Splits a span into pieces whose characters exist in one font and shapes each piece.
    fn shape_span(&mut self, text: &str, span: Range<usize>, face: FaceId, line: &mut ShapedLine) {
        if text[span.clone()].is_ascii() {
            self.shape_run(text, span, face, line);
            return;
        }
        let mut run = span.start..span.start;
        let mut current = face;
        for (offset, grapheme) in text[span.clone()].grapheme_indices(true) {
            let index = span.start + offset;
            let wanted = self.face_for(grapheme, face);
            if wanted != current {
                self.shape_run(text, run.start..index, current, line);
                run.start = index;
                current = wanted;
            }
            run.end = index + grapheme.len();
        }
        self.shape_run(text, run, current, line);
    }

    fn shape_run(&mut self, text: &str, run: Range<usize>, face: FaceId, line: &mut ShapedLine) {
        if run.is_empty() {
            return;
        }
        let face = &mut self.faces[face.0];
        let scale = line.font_size / f32::from(face.font.units_per_em());
        let mut buffer = Buffer::new();
        buffer.push_str(&text[run.clone()]);
        buffer.guess_segment_properties();
        if let Err(error) = harfrust::shape(&ShaperFont::new(&face.font), &mut buffer, ShapeOptions::new()) {
            tracing::warn!(%error, "text could not be shaped");
            return;
        }
        let infos = buffer.glyph_infos();
        let positions = buffer.glyph_positions();
        let backwards = infos
            .first()
            .zip(infos.last())
            .is_some_and(|(first, last)| first.cluster > last.cluster);
        let mut clusters: Vec<(usize, f32, f32)> = Vec::with_capacity(infos.len());
        for (info, position) in infos.iter().zip(positions) {
            let index = run.start + info.cluster as usize;
            let advance = position.x_advance as f32 * scale;
            match clusters.last_mut() {
                Some((last, _, width)) if *last == index => *width += advance,
                _ => clusters.push((index, line.width, advance)),
            }
            if let Some(kind) = face.glyph(info.glyph_id) {
                line.glyphs.push(Glyph {
                    index,
                    position: Point::new(
                        line.width + position.x_offset as f32 * scale,
                        -position.y_offset as f32 * scale,
                    ),
                    kind,
                });
            }
            line.width += advance;
        }
        if backwards {
            for (index, x, width) in clusters {
                line.stops.push(Stop { index, x: x + width });
            }
            return;
        }
        for (position, (index, x, width)) in clusters.iter().enumerate() {
            // A ligature is one cluster but the caret can still stand between its letters.
            let end = clusters.get(position + 1).map_or(run.end, |next| next.0);
            let letters = &text[*index..end];
            let count = if letters.len() == 1 {
                1
            } else {
                letters.graphemes(true).count()
            };
            for (number, (offset, _)) in letters.grapheme_indices(true).enumerate() {
                line.stops.push(Stop {
                    index: index + offset,
                    x: x + width * number as f32 / count as f32,
                });
            }
        }
    }

    fn face_for(&mut self, grapheme: &str, preferred: FaceId) -> FaceId {
        let mut characters = grapheme.chars();
        let Some(first) = characters.next() else {
            return preferred;
        };
        let emoji = grapheme.contains('\u{fe0f}') || matches!(u32::from(first), 0x1f000..=0x1faff);
        if !emoji && (first.is_control() || self.faces[preferred.0].has_glyph(first)) {
            return preferred;
        }
        if let Some(known) = self.fallbacks.get(&(first, emoji)) {
            return known.unwrap_or(preferred);
        }
        let families = if emoji {
            [EMOJI_FAMILIES, FALLBACK_FAMILIES].concat()
        } else {
            [FALLBACK_FAMILIES, EMOJI_FAMILIES].concat()
        };
        let found = families.into_iter().find_map(|name| {
            self.collection.family_id(name)?;
            let face = self.face(&FaceKey {
                family: FontFamily::Named(name.into()),
                weight: 400,
                italic: false,
            });
            self.faces[face.0].has_glyph(first).then_some(face)
        });
        self.fallbacks.insert((first, emoji), found);
        found.unwrap_or(preferred)
    }

    fn face(&mut self, key: &FaceKey) -> FaceId {
        if let Some(id) = self.face_ids.get(key) {
            return *id;
        }
        let name = match &key.family {
            FontFamily::Ui => self.ui_family.as_str(),
            FontFamily::Mono => self.mono_family.as_str(),
            FontFamily::Named(name) => name,
        };
        let mut found = None;
        let mut query = self.collection.query(&mut self.sources);
        query.set_families([QueryFamily::Named(name), QueryFamily::Named("Inter")]);
        query.set_attributes(Attributes::new(
            FontWidth::NORMAL,
            if key.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            FontWeight::new(f32::from(key.weight)),
        ));
        query.matches_with(|candidate| {
            found = Some(candidate.clone());
            QueryStatus::Stop
        });
        drop(query);
        let face = found.and_then(|found| {
            let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(found.blob.clone());
            let font = Font::new(font::Blob::from(data), found.index)?;
            let settings: Vec<(harfrust::Tag, f32)> = found
                .synthesis
                .variation_settings()
                .map(|(tag, value)| (harfrust::Tag::new(&tag.to_bytes()), value))
                .collect();
            let font = if settings.is_empty() {
                font
            } else {
                font.instance_builder().variations(settings).build()
            };
            Some(Face::new(font, found.synthesis.skew()))
        });
        let id = if let Some(face) = face {
            self.faces.push(face);
            FaceId(self.faces.len() - 1)
        } else {
            tracing::error!(?key, "no usable font");
            debug_assert!(!self.faces.is_empty(), "the bundled font must load");
            FaceId(0)
        };
        self.face_ids.insert(key.clone(), id);
        id
    }
}

fn clip_spans(spans: &[FontSpan], range: Range<usize>) -> Vec<FontSpan> {
    spans
        .iter()
        .filter(|span| span.range.start < range.end && span.range.end > range.start)
        .map(|span| FontSpan {
            range: span.range.start.max(range.start) - range.start..span.range.end.min(range.end) - range.start,
            ..*span
        })
        .collect()
}

fn cache_key(text: &str, style: &TextStyle, spans: &[FontSpan], limits: (Option<f32>, Wrap)) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    style.family.hash(&mut hasher);
    style.size.to_bits().hash(&mut hasher);
    style.line_height.to_bits().hash(&mut hasher);
    (style.weight, style.italic).hash(&mut hasher);
    spans.hash(&mut hasher);
    (limits.0.map(f32::to_bits), limits.1).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_font_has_equal_advances_and_carets_at_every_letter() {
        let mut system = TextSystem::new();
        let style = TextStyle {
            family: FontFamily::Mono,
            ..TextStyle::default()
        };
        let line = system.shape("iW.m", &style, &[]);
        let step = line.width() / 4.0;
        for index in 0..=4 {
            assert!((line.x_for_index(index) - step * index as f32).abs() < 0.01);
        }
        assert_eq!(line.index_for_x(step * 1.9), 2);
        assert_eq!(line.index_under_x(step * 1.9), Some(1));
    }

    #[test]
    fn wrapping_covers_all_text_in_order() {
        let mut system = TextSystem::new();
        let text = "Ala ma kota, a kot ma Alę i bardzodługiewyrazybezspacjiktóresięniemieszczą.\n\nKoniec";
        let paragraph = system.layout(text, &TextStyle::default(), &[], Some(90.0), Wrap::Words);
        assert!(paragraph.lines().len() > 5);
        let mut position = 0;
        for line in paragraph.lines() {
            assert_eq!(text[position..line.range.start].trim(), "");
            assert!(line.line.width() <= 95.0, "{:?}", &text[line.range.clone()]);
            position = line.range.end;
        }
        assert_eq!(position, text.len());
    }

    #[test]
    fn missing_characters_come_from_other_fonts() {
        let mut system = TextSystem::new();
        let line = system.shape("a漢😀", &TextStyle::default(), &[]);
        assert_eq!(line.glyphs().len(), 3);
        // The emoji of Windows are layers of color, of which only the outline is drawn.
        let is_image = matches!(line.glyphs()[2].kind, crate::GlyphKind::Image { .. });
        assert_eq!(is_image, !cfg!(windows));
    }

    #[test]
    fn ellipsis_fits_the_width() {
        let mut system = TextSystem::new();
        let paragraph = system.layout(
            "a rather long title",
            &TextStyle::default(),
            &[],
            Some(60.0),
            Wrap::Ellipsis,
        );
        assert_eq!(paragraph.lines().len(), 1);
        assert!(paragraph.size().width <= 61.0);
    }
}
