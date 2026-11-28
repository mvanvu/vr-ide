//! Fonts: family resolution, cell metrics and the glyph cache.

use std::collections::HashMap;

use cosmic_text::fontdb;
use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight,
    Wrap,
};
use unicode_width::UnicodeWidthStr;

/// Monospace families tried, in order, when the generic `monospace` family of the platform does
/// not resolve to an installed face (fontconfig is only read on Linux / BSD).
const MONOSPACE_CANDIDATES: [&str; 9] = [
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "Cascadia Mono",
    "Consolas",
    "Menlo",
    "SF Mono",
    "Ubuntu Mono",
    "Courier New",
];

/// Longest grapheme cluster shaped as is; longer ones (runs of combining marks) are cut, so
/// one cell can never cost unbounded shaping time or cache memory.
const MAX_CLUSTER_BYTES: usize = 64;

/// Non-ASCII clusters kept before the cache is emptied and refilled with what is on screen.
const CACHE_LIMIT: usize = 4096;

/// Fallback families tried for a cluster the configured family cannot keep inside its cells.
const MAX_FALLBACKS: usize = 12;

/// Letters whose ink sets the cell height: the Vietnamese letters with marks above (stacked ones
/// are the tallest) or below, and descenders.
const PROBE: &str = "ấầẩẫậắằẳẵặếềểễệốồổỗộớờởỡợứừửữựỳýỷỹỵẠẸỊỌỤ\
                     ẤẦẨẪẬẮẰẲẴẶẾỀỂỄỆỐỒỔỖỘỚỜỞỠỢỨỪỬỮỰẢẺỈỎỦỶÃĨŨỸÕỴgjpqy";

/// Largest font size accepted, in points.
const MAX_SIZE_PT: f32 = 200.0;

/// Pixels per point at scale 1 (96 dpi).
const PX_PER_PT: f32 = 96.0 / 72.0;

/// The font the grid is drawn with.
#[derive(Debug, Clone, PartialEq)]
pub struct FontConfig {
    /// Family name; `None` is the platform's monospace family.
    pub family: Option<String>,
    /// Size in points (at scale 1, 1 pt = 4/3 px).
    pub size_pt: f32,
    /// Line height as a factor of the font size.
    pub line_height: f32,
    /// HiDPI scale factor of the window.
    pub scale: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: None,
            // The settings' default size.
            size_pt: 11.0,
            line_height: 1.2,
            scale: 1.0,
        }
    }
}

/// Why a font configuration could not be used; the font set keeps (or falls back to) a working
/// one, so the caller shows this as a warning.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FontError {
    #[error("font family \"{0}\" is not installed; using the default monospace font")]
    FamilyNotFound(String),
    #[error("font size {0} is not a positive number; using the default size")]
    InvalidSize(f32),
    #[error("line height {0} is not between 0.5 and 4; using the default line height")]
    InvalidLineHeight(f32),
    #[error("scale factor {0} is not a positive number; using 1")]
    InvalidScale(f32),
}

/// Bold and italic, the style parts that change the glyph shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct GlyphStyle {
    pub bold: bool,
    pub italic: bool,
}

impl GlyphStyle {
    const fn slot(self) -> usize {
        self.bold as usize | (self.italic as usize) << 1
    }
}

/// One rasterised glyph image, placed relative to the top-left corner of its cell.
#[derive(Debug, Clone)]
pub struct GlyphImage {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// `true`: `data` is RGBA (colour emoji); `false`: `data` is an alpha mask.
    pub color: bool,
    pub data: Vec<u8>,
}

/// Cell size and the positions of lines inside a cell, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellMetrics {
    pub width: u32,
    pub height: u32,
    /// Baseline, from the cell top.
    pub baseline: i32,
    /// Underline row, from the cell top.
    pub underline: i32,
    /// Strikethrough row, from the cell top.
    pub strike: i32,
    /// Thickness of underline, strikethrough and the bar / underline cursors.
    pub line: u32,
}

type Entry = [Option<Box<[GlyphImage]>>; 4];

/// The resolved font, its cell metrics and the glyph cache.
///
/// The cache is keyed by (grapheme cluster, bold/italic); it is emptied whenever size or scale
/// change, so every entry belongs to the current pixel size.
pub struct FontSet {
    system: FontSystem,
    swash: SwashCache,
    shaper: Buffer,
    config: FontConfig,
    /// The installed family name the configuration resolved to.
    family: String,
    font_px: f32,
    /// See [`FontSet::fallback_families`].
    fallbacks: Vec<String>,
    /// Ink of the full block in the configured family, as (top, bottom) from the baseline.
    line_box: (i32, i32),
    metrics: CellMetrics,
    ascii: Vec<Option<Box<[GlyphImage]>>>,
    clusters: HashMap<Box<str>, Entry>,
    cache_limit: usize,
}

impl std::fmt::Debug for FontSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontSet")
            .field("config", &self.config)
            .field("family", &self.family)
            .field("metrics", &self.metrics)
            .finish_non_exhaustive()
    }
}

impl FontSet {
    /// Loads the system fonts (slow: up to a second; do it once) and applies `config`. A config
    /// that cannot be used gives the error back with a working one applied instead: a missing
    /// family keeps the asked size and line height (as [`FontSet::set_config`] callers do on a
    /// reload), anything else gives the default config.
    #[must_use]
    pub fn new(config: &FontConfig) -> (Self, Option<FontError>) {
        Self::with_font_system(system_font_system(), config)
    }

    /// As [`FontSet::new`] over a font system the caller built (tests, bundled fonts).
    #[must_use]
    pub fn with_font_system(system: FontSystem, config: &FontConfig) -> (Self, Option<FontError>) {
        let mut set = Self {
            shaper: Buffer::new_empty(Metrics::new(16.0, 16.0)),
            system,
            swash: SwashCache::new(),
            config: FontConfig::default(),
            family: String::new(),
            font_px: 16.0,
            fallbacks: Vec::new(),
            line_box: (0, 0),
            metrics: CellMetrics {
                width: 1,
                height: 1,
                baseline: 1,
                underline: 1,
                strike: 1,
                line: 1,
            },
            ascii: Vec::new(),
            clusters: HashMap::new(),
            cache_limit: CACHE_LIMIT,
        };
        let fallback = FontConfig {
            scale: valid_scale(config.scale).unwrap_or(1.0),
            ..FontConfig::default()
        };
        match set.set_config(config) {
            Ok(()) => (set, None),
            Err(e @ FontError::FamilyNotFound(_)) => {
                let platform = FontConfig {
                    family: None,
                    ..config.clone()
                };
                if set.set_config(&platform).is_err() {
                    let family = set.resolve_family(None).unwrap_or_default();
                    set.apply(fallback, family);
                }
                (set, Some(e))
            }
            Err(e) => {
                let family = set.resolve_family(None).unwrap_or_default();
                set.apply(fallback, family);
                (set, Some(e))
            }
        }
    }

    /// Applies a new configuration (settings reload). On error nothing changes.
    pub fn set_config(&mut self, config: &FontConfig) -> Result<(), FontError> {
        if !(config.size_pt.is_finite() && config.size_pt > 0.0 && config.size_pt <= MAX_SIZE_PT) {
            return Err(FontError::InvalidSize(config.size_pt));
        }
        if !(config.line_height.is_finite() && (0.5..=4.0).contains(&config.line_height)) {
            return Err(FontError::InvalidLineHeight(config.line_height));
        }
        let scale = valid_scale(config.scale).ok_or(FontError::InvalidScale(config.scale))?;
        let family = self.resolve_family(config.family.as_deref())?;
        self.apply(
            FontConfig {
                scale,
                ..config.clone()
            },
            family,
        );
        Ok(())
    }

    /// Changes only the scale factor (the window moved to another screen).
    pub fn set_scale(&mut self, scale: f32) -> Result<(), FontError> {
        let config = FontConfig {
            scale,
            ..self.config.clone()
        };
        self.set_config(&config)
    }

    #[must_use]
    pub fn config(&self) -> &FontConfig {
        &self.config
    }

    /// The installed family the grid uses.
    #[must_use]
    pub fn family(&self) -> &str {
        &self.family
    }

    #[must_use]
    pub fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    /// Font size in device pixels.
    #[must_use]
    pub fn font_px(&self) -> f32 {
        self.font_px
    }

    /// Number of grapheme / style pairs rasterised so far.
    #[must_use]
    pub fn cached_glyphs(&self) -> usize {
        let ascii = self.ascii.iter().filter(|e| e.is_some()).count();
        let other: usize = self
            .clusters
            .values()
            .map(|e| e.iter().filter(|s| s.is_some()).count())
            .sum();
        ascii + other
    }

    /// The images of one grapheme cluster, rasterised on first use.
    pub fn glyph(&mut self, cluster: &str, style: GlyphStyle) -> &[GlyphImage] {
        let cluster = &cluster[..cluster.floor_char_boundary(MAX_CLUSTER_BYTES)];
        let slot = style.slot();
        let bytes = cluster.as_bytes();
        if bytes.len() == 1 && bytes[0] < 128 {
            let index = usize::from(bytes[0]) * 4 + slot;
            if self.ascii[index].is_none() {
                self.ascii[index] = Some(self.rasterize(cluster, style));
            }
            return self.ascii[index].as_deref().unwrap_or_default();
        }
        let present = self
            .clusters
            .get(cluster)
            .is_some_and(|e| e[slot].is_some());
        if !present {
            let images = self.rasterize(cluster, style);
            if self.clusters.len() >= self.cache_limit && !self.clusters.contains_key(cluster) {
                self.clusters.clear();
            }
            self.clusters.entry(cluster.into()).or_default()[slot] = Some(images);
        }
        self.clusters
            .get(cluster)
            .and_then(|e| e[slot].as_deref())
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn set_cache_limit(&mut self, limit: usize) {
        self.cache_limit = limit;
        self.clusters.clear();
    }

    fn resolve_family(&self, wanted: Option<&str>) -> Result<String, FontError> {
        let db = self.system.db();
        let installed = |name: &str| -> Option<String> {
            db.faces().find_map(|face| {
                face.families
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(n, _)| n.clone())
            })
        };
        if let Some(name) = wanted {
            return installed(name.trim()).ok_or_else(|| FontError::FamilyNotFound(name.into()));
        }
        let generic = db.family_name(&Family::Monospace).to_owned();
        let found = installed(&generic)
            .or_else(|| MONOSPACE_CANDIDATES.iter().find_map(|n| installed(n)))
            .or_else(|| {
                db.faces()
                    .find(|f| f.monospaced)
                    .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
            });
        // No monospace face at all: shaping still falls back to whatever is installed.
        Ok(found.unwrap_or(generic))
    }

    fn apply(&mut self, config: FontConfig, family: String) {
        self.font_px = config.size_pt * PX_PER_PT * config.scale;
        let line_px = (self.font_px * config.line_height).round().max(1.0);
        self.config = config;
        self.family = family;
        self.shaper = Buffer::new(&mut self.system, Metrics::new(self.font_px, line_px));
        self.shaper.set_wrap(Wrap::None);
        self.ascii = vec![None; 128 * 4];
        self.clusters.clear();

        // Cell width from the advance of a full-width Latin letter, baseline from the font's
        // ascent centred in the line.
        let attrs = Attrs::new().family(Family::Name(&self.family));
        self.shaper.set_text("M", &attrs, Shaping::Advanced, None);
        self.shaper.shape_until_scroll(&mut self.system, false);
        let (advance, baseline) = self
            .shaper
            .layout_runs()
            .next()
            .map(|run| (run.glyphs.first().map_or(0.0, |g| g.w), run.line_y))
            .unwrap_or((0.0, self.font_px * 0.8));
        let advance = if advance > 0.0 {
            advance
        } else {
            self.font_px * 0.6
        };
        let width = (advance.round() as u32).max(1);
        self.fallbacks = self.fallback_families();
        // The cell clips every glyph, so it must hold the tallest and deepest letters (stacked
        // Vietnamese marks reach above the font's ascent); a line height too small for them
        // grows the cell. Within the cell the baseline stays centred where they fit.
        self.metrics.width = width;
        let (ink_top, ink_bottom) = self.probe_ink();
        let line_px = line_px as i32;
        let height = line_px.max(ink_bottom - ink_top);
        let baseline = (baseline.round() as i32 + (height - line_px) / 2)
            .clamp(-ink_top, height - ink_bottom)
            .clamp(1, height);
        let height = height as u32;
        let line = (self.font_px / 14.0).round().max(1.0) as u32;
        let below = (height as i32 - line as i32).max(0);
        self.metrics = CellMetrics {
            width,
            height,
            baseline,
            underline: (baseline + line as i32).min(below),
            strike: (baseline - (self.font_px * 0.3).round() as i32).clamp(0, below),
            line,
        };
    }

    /// The images of one cluster in the configured family. A font may lack the precomposed form
    /// of a letter and not stack the decomposed marks either (DejaVu Sans Mono has no "ấ" and puts
    /// the acute of "â" + U+0301 into the next cell, where the cell clip drops it); such a cluster
    /// is drawn from a fallback family that keeps it inside its own cells, as Pango-based
    /// terminals do, and with its stray marks stacked into the cell when no family can.
    fn rasterize(&mut self, cluster: &str, style: GlyphStyle) -> Box<[GlyphImage]> {
        let family = self.family.clone();
        let images = self.shape(cluster, &family, style);
        let box_width = self.metrics.width as i32 * cluster.width().clamp(1, 2) as i32;
        if !has_strays(&images, box_width) {
            return self.reach_cell_edges(cluster, images).into();
        }
        // The first fallback whose ink stays inside the configured family's line box (its full
        // block), so the cell does not grow and box-drawing glyphs keep joining; failing that the
        // shortest one (Noto Sans Mono stacks Vietnamese capitals far above that box).
        let baseline = self.metrics.baseline;
        let (box_top, box_bottom) = self.line_box;
        let mut shortest: Option<(i32, Vec<GlyphImage>)> = None;
        for fallback in self.fallbacks.clone() {
            let other = self.shape(cluster, &fallback, style);
            if other.is_empty() || has_strays(&other, box_width) {
                continue;
            }
            let top = other.iter().map(|i| i.top).min().unwrap_or(0) - baseline;
            let bottom = other
                .iter()
                .map(|i| i.top + i.height as i32)
                .max()
                .unwrap_or(0)
                - baseline;
            if top >= box_top && bottom <= box_bottom {
                return fit_width(other, box_width).into();
            }
            if shortest.as_ref().is_none_or(|(h, _)| bottom - top < *h) {
                shortest = Some((bottom - top, other));
            }
        }
        shortest
            .map_or_else(
                || stack_strays(images, box_width),
                |(_, images)| fit_width(images, box_width),
            )
            .into()
    }

    fn shape(&mut self, cluster: &str, family: &str, style: GlyphStyle) -> Vec<GlyphImage> {
        let attrs = Attrs::new()
            .family(Family::Name(family))
            .weight(if style.bold {
                Weight::BOLD
            } else {
                Weight::NORMAL
            })
            .style(if style.italic {
                Style::Italic
            } else {
                Style::Normal
            });
        self.shaper
            .set_text(cluster, &attrs, Shaping::Advanced, None);
        self.shaper.shape_until_scroll(&mut self.system, false);
        let glyphs: Vec<_> = self
            .shaper
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| g.physical((0.0, 0.0), 1.0)))
            .collect();
        let baseline = self.metrics.baseline;
        glyphs
            .into_iter()
            .filter_map(|glyph| {
                let image = self
                    .swash
                    .get_image_uncached(&mut self.system, glyph.cache_key)?;
                let color = match image.content {
                    SwashContent::Mask => false,
                    SwashContent::Color => true,
                    SwashContent::SubpixelMask => return None,
                };
                (image.placement.width > 0 && image.placement.height > 0).then(|| GlyphImage {
                    left: glyph.x + image.placement.left,
                    top: baseline + glyph.y - image.placement.top,
                    width: image.placement.width,
                    height: image.placement.height,
                    color,
                    data: image.data,
                })
            })
            .collect()
    }

    /// Box-drawing, block and powerline glyphs join their neighbours only if they reach the cell
    /// edges. Their font draws them to its own line box (the full block); when the cell is taller
    /// than that box (it grew to hold stacked marks), an edge that reaches the box is stretched to
    /// the cell edge.
    fn reach_cell_edges(&self, cluster: &str, mut images: Vec<GlyphImage>) -> Vec<GlyphImage> {
        let mut chars = cluster.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return images;
        };
        if !matches!(c, '\u{2500}'..='\u{259F}' | '\u{E0B0}'..='\u{E0BF}') {
            return images;
        }
        let baseline = self.metrics.baseline;
        let height = self.metrics.height as i32;
        let (box_top, box_bottom) = self.line_box;
        for image in images.iter_mut().filter(|i| !i.color && i.height > 0) {
            let bottom = image.top + image.height as i32;
            let new_top = if image.top - baseline <= box_top {
                image.top.min(0)
            } else {
                image.top
            };
            let new_bottom = if bottom - baseline >= box_bottom {
                bottom.max(height)
            } else {
                bottom
            };
            if (new_top, new_bottom) == (image.top, bottom) {
                continue;
            }
            let (old_h, new_h) = (image.height as usize, (new_bottom - new_top) as usize);
            let width = image.width as usize;
            let mut data = Vec::with_capacity(new_h * width);
            for row in 0..new_h {
                let src = row * old_h / new_h;
                data.extend_from_slice(&image.data[src * width..(src + 1) * width]);
            }
            image.top = new_top;
            image.height = new_h as u32;
            image.data = data;
        }
        images
    }

    /// Families tried for a cluster the configured one cannot keep in its cells: the installed
    /// monospace candidates, then other monospaced families, at most [`MAX_FALLBACKS`].
    fn fallback_families(&self) -> Vec<String> {
        let db = self.system.db();
        let monospaced = db
            .faces()
            .filter(|f| f.monospaced)
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()));
        let candidates = MONOSPACE_CANDIDATES
            .iter()
            .filter(|name| {
                db.faces()
                    .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
            })
            .map(|name| (*name).to_owned())
            .chain(monospaced);
        let mut families: Vec<String> = Vec::new();
        for name in candidates {
            if families.len() == MAX_FALLBACKS {
                break;
            }
            if !name.eq_ignore_ascii_case(&self.family)
                && !families.iter().any(|f| f.eq_ignore_ascii_case(&name))
            {
                families.push(name);
            }
        }
        families
    }

    /// Ink extent of the tallest and deepest letters relative to the baseline, as (top, bottom):
    /// what the cell must hold so no letter is clipped.
    fn probe_ink(&mut self) -> (i32, i32) {
        let saved = self.metrics.baseline;
        self.metrics.baseline = 0;
        let family = self.family.clone();
        let block = self.shape("\u{2588}", &family, GlyphStyle::default());
        self.line_box = match (
            block.iter().map(|i| i.top).min(),
            block.iter().map(|i| i.top + i.height as i32).max(),
        ) {
            (Some(top), Some(bottom)) => (top, bottom),
            _ => (i32::MIN, i32::MAX),
        };
        let (mut top, mut bottom) = (0, 0);
        for c in PROBE.chars() {
            let mut buf = [0; 4];
            for image in self.rasterize(c.encode_utf8(&mut buf), GlyphStyle::default()) {
                top = top.min(image.top);
                bottom = bottom.max(image.top + image.height as i32);
            }
        }
        self.metrics.baseline = saved;
        (top, bottom)
    }
}

/// Whether the cell clip would drop part of a cluster (`box_width` wide) that its font failed to
/// place: an image lying wholly outside the cells, or a mark (any image after the first) reaching
/// out of them by more than the antialiased column plain letters overhang by.
fn has_strays(images: &[GlyphImage], box_width: i32) -> bool {
    images
        .iter()
        .enumerate()
        .any(|(index, image)| is_stray(index, image, box_width))
}

fn is_stray(index: usize, image: &GlyphImage, box_width: i32) -> bool {
    let right = image.left + image.width as i32;
    image.left >= box_width
        || right <= 0
        || (index > 0 && (image.left < -1 || right > box_width + 1))
}

/// Last resort when no installed family keeps a cluster in its cells: every stray image is moved
/// back into the cells (by whole cell boxes when it lies wholly outside) and lifted above the
/// rest of the ink, so a tone mark that the font failed to stack on a circumflex or breve still
/// shows above it.
fn stack_strays(mut images: Vec<GlyphImage>, box_width: i32) -> Vec<GlyphImage> {
    if box_width <= 0 {
        return images;
    }
    let strays: Vec<bool> = images
        .iter()
        .enumerate()
        .map(|(index, image)| is_stray(index, image, box_width))
        .collect();
    let mut top = images
        .iter()
        .zip(&strays)
        .filter(|(_, stray)| !**stray)
        .map(|(image, _)| image.top)
        .min();
    for (image, _) in images.iter_mut().zip(&strays).filter(|(_, stray)| **stray) {
        let width = image.width as i32;
        if image.left >= box_width || image.left + width <= 0 {
            image.left -= image.left.div_euclid(box_width) * box_width;
        }
        image.left = image.left.min(box_width - width).max(0);
        if let Some(top) = top {
            image.top = image.top.min(top - image.height as i32 - 1);
        }
        top = Some(top.map_or(image.top, |t| t.min(image.top)));
    }
    images
}

/// A fallback family's letter can be wider than the configured family's cell (Liberation Mono's
/// "Ử" has its horn two columns past an 11 px cell): it is moved into the cells, and narrowed to
/// them when it is wider, so the clip cuts nothing.
fn fit_width(mut images: Vec<GlyphImage>, box_width: i32) -> Vec<GlyphImage> {
    let (Some(left), Some(right)) = (
        images.iter().map(|i| i.left).min(),
        images.iter().map(|i| i.left + i.width as i32).max(),
    ) else {
        return images;
    };
    if box_width <= 0 || (left >= 0 && right <= box_width) {
        return images;
    }
    let ink = right - left;
    if ink <= box_width {
        let dx = if left < 0 { -left } else { box_width - right };
        for image in &mut images {
            image.left += dx;
        }
        return images;
    }
    for image in &mut images {
        let x0 = (image.left - left) * box_width / ink;
        let x1 = ((image.left + image.width as i32 - left) * box_width + ink - 1) / ink;
        let width = (x1 - x0).max(1) as usize;
        let channels = if image.color { 4 } else { 1 };
        image.data = narrow(&image.data, image.width as usize, width, channels);
        image.left = x0;
        image.width = width as u32;
    }
    images
}

/// Rows of `from` pixels (each `channels` bytes) resampled to `to` pixels by area averaging, so a
/// narrowed stroke keeps its coverage instead of losing whole columns.
fn narrow(data: &[u8], from: usize, to: usize, channels: usize) -> Vec<u8> {
    let stride = from * channels;
    let rows = data.len().checked_div(stride).unwrap_or(0);
    let mut out = Vec::with_capacity(rows * to * channels);
    for row in data.chunks_exact(stride.max(1)).take(rows) {
        for x in 0..to {
            // Source span of this pixel in units of 1/`to` source pixels.
            let (start, end) = (x * from, (x + 1) * from);
            for c in 0..channels {
                let mut sum = 0;
                for sx in start / to..end.div_ceil(to) {
                    let lo = start.max(sx * to);
                    let hi = end.min((sx + 1) * to);
                    sum += usize::from(row[sx * channels + c]) * (hi - lo);
                }
                out.push(((sum + from / 2) / from).min(255) as u8);
            }
        }
    }
    out
}

fn valid_scale(scale: f32) -> Option<f32> {
    (scale.is_finite() && scale > 0.0 && scale <= 16.0).then_some(scale)
}

/// A font system over the installed fonts, keeping the platform's monospace family (cosmic-text's
/// own constructor replaces it with a fixed name).
#[must_use]
pub fn system_font_system() -> FontSystem {
    let db = system_database();
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".to_owned());
    FontSystem::new_with_locale_and_db(locale, db)
}

/// The installed fonts, with the generic `monospace` family set to what fontconfig would pick
/// where fontconfig is the platform's font configuration.
#[must_use]
pub(crate) fn system_database() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
    if let Some(family) = fontconfig_monospace(&db) {
        db.set_monospace_family(family);
    }
    db
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
use fontconfig_parser::Alias;

/// fontconfig's match for `monospace` among the installed families. fontdb takes the first
/// preferred name of the last `monospace` alias, installed or not (e.g. "FreeMono" from a
/// late conf.d file); fontconfig instead tries every alias in order.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
fn fontconfig_monospace(db: &fontdb::Database) -> Option<String> {
    use std::path::{Path, PathBuf};

    // The files fontdb reads, in the same order.
    let mut config = fontconfig_parser::FontConfig::default();
    if let Some(file) = std::env::var_os("FONTCONFIG_FILE") {
        let _ = config.merge_config(Path::new(&file));
    } else {
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")));
        let user_read = xdg.is_some_and(|dir| {
            config
                .merge_config(&dir.join("fontconfig/fonts.conf"))
                .is_ok()
        });
        if !user_read {
            let _ = config.merge_config(Path::new("/etc/fonts/local.conf"));
        }
        let _ = config.merge_config(Path::new("/etc/fonts/fonts.conf"));
    }
    preferred_monospace(&config.aliases, |name| {
        db.faces()
            .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
    })
}

/// The family fontconfig's alias rules put first for `monospace`, among installed ones: every
/// rule's `<prefer>` list is inserted before `monospace` in rule order, `<accept>` right after it
/// (so later rules come first), `<default>` at the end.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
fn preferred_monospace(aliases: &[Alias], installed: impl Fn(&str) -> bool) -> Option<String> {
    let rules: Vec<&Alias> = aliases
        .iter()
        .filter(|a| a.alias.eq_ignore_ascii_case("monospace"))
        .collect();
    let prefer = rules.iter().flat_map(|a| a.prefer.iter());
    let accept = rules.iter().rev().flat_map(|a| a.accept.iter());
    let default = rules.iter().flat_map(|a| a.default.iter());
    prefer
        .chain(accept)
        .chain(default)
        .find(|name| installed(name))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> FontSet {
        let (set, err) = FontSet::new(&FontConfig::default());
        assert_eq!(err, None);
        set
    }

    #[test]
    fn the_glyph_cache_is_bounded() {
        let mut set = set();
        set.set_cache_limit(8);
        for c in 'α'..='ω' {
            set.glyph(&c.to_string(), GlyphStyle::default());
            assert!(
                set.cached_glyphs() <= 8 + 128 * 4,
                "{}",
                set.cached_glyphs()
            );
        }
        let non_ascii = set.cached_glyphs() - set.ascii.iter().filter(|e| e.is_some()).count();
        assert!(non_ascii <= 8, "{non_ascii}");
    }

    #[test]
    fn overlong_clusters_are_cut_before_shaping_and_caching() {
        let mut set = set();
        let long = format!("e{}", "\u{0301}".repeat(5000));
        let images = set.glyph(&long, GlyphStyle::default()).len();
        assert!(images <= MAX_CLUSTER_BYTES, "{images}");
        assert!(set.clusters.keys().all(|k| k.len() <= MAX_CLUSTER_BYTES));
    }

    #[test]
    fn font_sizes_above_the_cap_are_refused() {
        let mut set = set();
        let big = FontConfig {
            size_pt: 300.0,
            ..FontConfig::default()
        };
        assert_eq!(set.set_config(&big), Err(FontError::InvalidSize(300.0)));
    }

    #[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
    #[test]
    fn the_monospace_alias_takes_the_first_installed_preferred_family_in_config_order() {
        let alias = |name: &str, prefer: &[&str], default: &[&str]| Alias {
            alias: name.into(),
            prefer: prefer.iter().map(|s| (*s).into()).collect(),
            accept: Vec::new(),
            default: default.iter().map(|s| (*s).into()).collect(),
        };
        let aliases = [
            alias("Courier", &[], &["monospace"]),
            alias(
                "monospace",
                &["Missing Mono", "DejaVu Sans Mono", "Noto Mono"],
                &[],
            ),
            alias("monospace", &["FreeMono"], &[]),
            alias("monospace", &[], &["Last Resort Mono"]),
        ];
        let installed = |n: &str| n != "Missing Mono";
        assert_eq!(
            preferred_monospace(&aliases, installed).as_deref(),
            Some("DejaVu Sans Mono")
        );
        assert_eq!(
            preferred_monospace(&aliases[2..], |n| n == "Last Resort Mono").as_deref(),
            Some("Last Resort Mono")
        );
        assert_eq!(preferred_monospace(&aliases, |_| false), None);
    }

    /// The machine check from QC: `fc-match monospace` names "DejaVu Sans Mono" here. Runs only
    /// where that family is installed and fontconfig's config is the system one.
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
    #[test]
    fn the_default_family_is_the_fontconfig_monospace_match() {
        let set = set();
        let dejavu = set
            .system
            .db()
            .faces()
            .any(|f| f.families.iter().any(|(n, _)| n == "DejaVu Sans Mono"));
        let system_config = std::env::var_os("FONTCONFIG_FILE").is_none()
            && std::path::Path::new("/etc/fonts/conf.d/60-latin.conf").exists();
        if !(dejavu && system_config) {
            return;
        }
        assert_eq!(set.family(), "DejaVu Sans Mono");
    }

    /// Every Vietnamese letter with a diacritic, lower and upper case.
    const VIETNAMESE: &str = "àáảãạăằắẳẵặâầấẩẫậèéẻẽẹêềếểễệìíỉĩịòóỏõọôồốổỗộơờớởỡợùúủũụưừứửữựỳýỷỹỵđ\
                              ÀÁẢÃẠĂẰẮẲẴẶÂẦẤẨẪẬÈÉẺẼẸÊỀẾỂỄỆÌÍỈĨỊÒÓỎÕỌÔỒỐỔỖỘƠỜỚỞỠỢÙÚỦŨỤƯỪỨỬỮỰỲÝỶỸỴĐ";

    /// Letters without tone marks, the widest of each family: how far plain text already overhangs
    /// the cell (the width is the rounded advance).
    const PLAIN: &str = "WwMmƯƠươ";

    /// Ink of one cluster as (left, top, right, bottom), relative to the cell's top-left corner.
    fn ink(set: &mut FontSet, cluster: &str, style: GlyphStyle) -> Option<(i32, i32, i32, i32)> {
        let images = set.glyph(cluster, style);
        let left = images.iter().map(|i| i.left).min()?;
        let top = images.iter().map(|i| i.top).min()?;
        let right = images.iter().map(|i| i.left + i.width as i32).max()?;
        let bottom = images.iter().map(|i| i.top + i.height as i32).max()?;
        Some((left, top, right, bottom))
    }

    /// The font sizes the sweeps cover, in points.
    const SIZES: [f32; 11] = [
        6.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 20.0, 28.0, 40.0,
    ];

    /// AC-21: no part of a Vietnamese letter is cut off by its cell or pushed out of it, at every
    /// size and at line heights from the smallest accepted to the largest (the cell clips every
    /// glyph). Line height and scale only move the baseline and the size, so the full line-height
    /// range is swept at the default size and four line heights at every size.
    #[test]
    fn every_vietnamese_letter_fits_its_cell_at_every_size_and_line_height() {
        let mut set = set();
        let mut cut = Vec::new();
        let configs = SIZES
            .iter()
            .flat_map(|&size| [0.5, 1.0, 1.2, 2.0].map(|lh| (size, lh, 1.0)))
            .chain([0.8, 1.5, 4.0].map(|lh| (11.0, lh, 1.0)))
            .chain([(11.0, 1.0, 1.5), (11.0, 1.2, 2.0), (14.0, 1.2, 1.25)]);
        for (size_pt, line_height, scale) in configs {
            let config = FontConfig {
                size_pt,
                line_height,
                scale,
                ..FontConfig::default()
            };
            set.set_config(&config).unwrap();
            let m = set.metrics();
            let (w, h) = (m.width as i32, m.height as i32);
            let slack = PLAIN
                .chars()
                .filter_map(|c| ink(&mut set, &c.to_string(), GlyphStyle::default()))
                .map(|(l, _, r, _)| (-l).max(r - w))
                .max()
                .unwrap_or(0)
                .max(1);
            for c in VIETNAMESE.chars() {
                let cluster = c.to_string();
                let (l, t, r, b) = ink(&mut set, &cluster, GlyphStyle::default())
                    .unwrap_or_else(|| panic!("{c} draws nothing"));
                // Horizontally the cell width is the rounded advance, so plain letters overhang
                // it at some sizes (W and w by an antialiased column, the horn of Ư by more); no
                // image may lie outside the cell, and no letter further out than plain ones.
                let outside = set
                    .glyph(&cluster, GlyphStyle::default())
                    .iter()
                    .any(|i| i.left >= w || i.left + i.width as i32 <= 0);
                if outside || t < 0 || b > h || l < -slack || r > w + slack {
                    cut.push(format!(
                        "{size_pt}pt x{line_height} @{scale} {c}: {l},{t}..{r},{b} in {w}x{h}"
                    ));
                }
            }
        }
        assert!(
            cut.is_empty(),
            "{} cut glyphs:\n{}",
            cut.len(),
            cut[..cut.len().min(40)].join("\n")
        );
    }

    /// Bold letters fit too (the bold face can be a pixel wider or taller).
    #[test]
    fn bold_vietnamese_letters_fit_their_cell() {
        let mut set = set();
        let bold = GlyphStyle {
            bold: true,
            italic: false,
        };
        for line_height in [1.0, 1.2] {
            set.set_config(&FontConfig {
                line_height,
                ..FontConfig::default()
            })
            .unwrap();
            let m = set.metrics();
            for c in VIETNAMESE.chars() {
                let (_, t, _, b) = ink(&mut set, &c.to_string(), bold).unwrap();
                assert!(
                    t >= 0 && b <= m.height as i32,
                    "bold {c}: {t}..{b} in {m:?}"
                );
            }
        }
    }

    /// Box-drawing and block glyphs still reach the top and bottom edges of the cell where they
    /// did before (line heights up to the default), so borders join up.
    #[test]
    fn box_drawing_glyphs_still_touch_the_cell_edges() {
        let mut set = set();
        let mut gaps = Vec::new();
        for size_pt in SIZES {
            for line_height in [0.5, 0.8, 1.0, 1.2] {
                set.set_config(&FontConfig {
                    size_pt,
                    line_height,
                    ..FontConfig::default()
                })
                .unwrap();
                let h = set.metrics().height as i32;
                for c in ["│", "█", "┃", "║"] {
                    let (_, t, _, b) = ink(&mut set, c, GlyphStyle::default()).unwrap();
                    if t > 0 || b < h {
                        gaps.push(format!("{size_pt}pt x{line_height} {c}: {t}..{b} in {h}"));
                    }
                }
            }
        }
        assert!(gaps.is_empty(), "{}", gaps.join("\n"));
    }

    fn mask(left: i32, top: i32, width: u32, height: u32) -> GlyphImage {
        GlyphImage {
            left,
            top,
            width,
            height,
            color: false,
            data: vec![255; (width * height) as usize],
        }
    }

    /// The last resort for a family-less cluster: a tone mark the font put into the next cell is
    /// moved back over the letter and above its other mark.
    #[test]
    fn stray_marks_are_stacked_into_the_cell_above_the_rest() {
        let letter = mask(1, 5, 7, 9);
        let circumflex = mask(2, 2, 5, 2);
        let acute = mask(12, 2, 3, 2);
        let images = vec![letter, circumflex, acute];
        assert!(has_strays(&images, 9));
        let stacked = stack_strays(images, 9);
        assert!(!has_strays(&stacked, 9));
        let acute = &stacked[2];
        assert_eq!(acute.left, 3, "moved back by one cell");
        assert!(
            acute.top + acute.height as i32 <= 2,
            "above the circumflex: {acute:?}"
        );
        // A mark reaching out of the cell by a few columns is pulled in.
        let hook = stack_strays(vec![mask(0, 5, 9, 9), mask(7, 1, 4, 3)], 9);
        assert_eq!(hook[1].left + hook[1].width as i32, 9);
    }

    /// A fallback letter wider than the cell is narrowed into it, keeping its coverage.
    #[test]
    fn wide_fallback_letters_are_fitted_into_the_cell() {
        let shifted = fit_width(vec![mask(-1, 0, 5, 3)], 9);
        assert_eq!(shifted[0].left, 0);
        let fitted = fit_width(vec![mask(1, 0, 12, 3)], 11);
        assert_eq!((fitted[0].left, fitted[0].width), (0, 11));
        assert!(
            fitted[0].data.iter().all(|&a| a == 255),
            "full coverage stays full"
        );
        assert_eq!(fitted[0].data.len(), 11 * 3);
        // Area averaging: two columns into one keeps the mean.
        assert_eq!(narrow(&[0, 255, 255, 255], 4, 2, 1), vec![128, 255]);
    }
}
