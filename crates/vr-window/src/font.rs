//! Fonts: family resolution, cell metrics and the glyph cache.

use std::collections::HashMap;

use cosmic_text::fontdb;
use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight,
    Wrap,
};
use unicode_width::UnicodeWidthStr;

/// The family used when no `font_family` is set (JetBrains Mono, SIL OFL, embedded in the binary).
/// Letters it lacks (box drawing aside, CJK, some symbols) come from the fallback families.
pub(crate) const BUNDLED_FAMILY: &str = "JetBrains Mono";

/// Regular, bold, italic and bold italic faces of [`BUNDLED_FAMILY`].
const BUNDLED_FACES: [&[u8]; 4] = [
    include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
];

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

/// Fallback families drawn before the other candidates: their stroke weight sits closest to the
/// usual DejaVu-like primary, so a fallback letter does not look heavier than its neighbours
/// (Noto Sans Mono strokes are heavier).
const FALLBACK_FIRST: [&str; 1] = ["Liberation Mono"];

/// Longest grapheme cluster shaped as is; longer ones (runs of combining marks) are cut, so
/// one cell can never cost unbounded shaping time or cache memory.
const MAX_CLUSTER_BYTES: usize = 64;

/// Non-ASCII clusters kept before the cache is emptied and refilled with what is on screen.
const CACHE_LIMIT: usize = 4096;

/// Fallback families tried for a cluster the configured family cannot keep inside its cells.
const MAX_FALLBACKS: usize = 12;

/// Pixels by which a box-drawing glyph may miss its font's line box and still count as reaching
/// it (the half blocks end a pixel inside the full block in some fonts).
const EDGE_SLACK: i32 = 2;

/// Letters whose ink sets the cell height: the Vietnamese letters with marks above (stacked ones
/// are the tallest) or below, and descenders.
const PROBE: &str = "ấầẩẫậắằẳẵặếềểễệốồổỗộớờởỡợứừửữựỳýỷỹỵẠẸỊỌỤ\
                     ẤẦẨẪẬẮẰẲẴẶẾỀỂỄỆỐỒỔỖỘỚỜỞỠỢỨỪỬỮỰẢẺỈỎỦỶÃĨŨỸÕỴgjpqy";

/// Largest font size accepted, in points.
const MAX_SIZE_PT: f32 = 200.0;

/// Largest ink height of an icon as a fraction of the cell height, leaving a margin above and
/// below so the ink never meets the cell clip.
const ICON_HEIGHT: f32 = 0.9;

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

/// One slot per (bold, italic, drawn into one or two cells).
type Entry = [Option<Box<[GlyphImage]>>; 8];

/// The resolved font, its cell metrics and the glyph cache.
///
/// The cache is keyed by (grapheme cluster, bold/italic, cells); it is emptied whenever size or scale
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

    /// The images of one grapheme cluster in the cells its width takes, rasterised on first use.
    pub fn glyph(&mut self, cluster: &str, style: GlyphStyle) -> &[GlyphImage] {
        let cells = cluster.width().clamp(1, 2) as u16;
        self.glyph_in(cluster, style, cells)
    }

    /// The images of one grapheme cluster drawn into `cells` cells (1 or 2; a cell can be forced
    /// wider than its symbol), rasterised on first use.
    pub fn glyph_in(&mut self, cluster: &str, style: GlyphStyle, cells: u16) -> &[GlyphImage] {
        let cluster = &cluster[..cluster.floor_char_boundary(MAX_CLUSTER_BYTES)];
        let cells = cells.clamp(1, 2);
        let slot = style.slot() | usize::from(cells - 1) << 2;
        let bytes = cluster.as_bytes();
        if bytes.len() == 1 && bytes[0] < 128 {
            let index = usize::from(bytes[0]) * 8 + slot;
            if self.ascii[index].is_none() {
                self.ascii[index] = Some(self.rasterize(cluster, style, cells));
            }
            return self.ascii[index].as_deref().unwrap_or_default();
        }
        let present = self
            .clusters
            .get(cluster)
            .is_some_and(|e| e[slot].is_some());
        if !present {
            let images = self.rasterize(cluster, style, cells);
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
        let found = installed(BUNDLED_FAMILY)
            .or_else(|| installed(&generic))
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
        self.ascii = vec![None; 128 * 8];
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
        // The cell clips every glyph, so it must hold the tallest and deepest letters the family
        // draws (stacked Vietnamese marks reach above its ascent); a line height too small for
        // them grows the cell. Within the cell the baseline stays centred where they fit.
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

    /// The images of one cluster in the configured family, for `cells` cells. A font may lack the
    /// precomposed form of a letter and not stack the decomposed marks either (DejaVu Sans Mono
    /// has no "ấ" and puts the acute of "â" + U+0301 into the next cell, where the cell clip drops
    /// it); such a cluster is drawn from a fallback family that keeps it inside its own cells, as
    /// Pango-based terminals do, and with its stray marks stacked into the cell when no family
    /// can. The cell is sized from the configured family alone, so a fallback letter is moved or
    /// squashed into the cell instead of growing it.
    fn rasterize(&mut self, cluster: &str, style: GlyphStyle, cells: u16) -> Box<[GlyphImage]> {
        let family = self.family.clone();
        let (images, _) = self.shape(cluster, &family, style);
        let box_width = self.metrics.width as i32 * i32::from(cells.clamp(1, 2));
        if let Some(icon) = crate::icons::is_icon(cluster)
            .then(|| self.icon(cluster, box_width))
            .flatten()
        {
            return icon.into();
        }
        if !has_strays(&images, box_width) {
            let images = self.reach_cell_edges(cluster, images);
            if cluster.chars().next().is_some_and(char::is_alphabetic) {
                let images = shift_into_cell(images, box_width);
                return fit_height(images, self.metrics.height as i32).into();
            }
            return self.snap_heavy_arms(cluster, style, images).into();
        }
        // The first fallback whose ink fits the cell as it is; failing that the shortest one
        // (Noto Sans Mono stacks Vietnamese capitals far above the configured family's ascent).
        let height = self.metrics.height as i32;
        let mut shortest: Option<(i32, Vec<GlyphImage>)> = None;
        for fallback in self.fallbacks.clone() {
            let (other, _) = self.shape(cluster, &fallback, style);
            if other.is_empty() || has_strays(&other, box_width) {
                continue;
            }
            let (top, bottom) = vertical_ink(&other);
            if top >= 0 && bottom <= height {
                return fit_width(other, box_width).into();
            }
            if shortest.as_ref().is_none_or(|(h, _)| bottom - top < *h) {
                shortest = Some((bottom - top, other));
            }
        }
        let images = shortest.map_or_else(
            || stack_strays(images, box_width),
            |(_, images)| fit_width(images, box_width),
        );
        fit_height(images, height).into()
    }

    /// An icon drawn from the bundled icon font, whatever the primary family is. The outline is
    /// scaled uniformly by min(box width / ink width, [`ICON_HEIGHT`] × cell height / ink height),
    /// so it keeps its shape and reaches either the box width or that share of the cell height,
    /// then centred both ways. `box_width` is one cell or two.
    fn icon(&mut self, cluster: &str, box_width: i32) -> Option<Vec<GlyphImage>> {
        let full_width = box_width;
        // A two-cell icon keeps half a cell of clear space on each side, so its ink never
        // touches the name that starts in the next cell.
        let cell = self.metrics.width as i32;
        let box_width = if box_width > cell {
            box_width - cell
        } else {
            box_width
        };
        let height = self.metrics.height as i32;
        let max_height = (ICON_HEIGHT * height as f32).floor() as i32;
        let line_px = (self.font_px * self.config.line_height).round().max(1.0);
        let mut px = height.max(1) as f32;
        let mut images = self.icon_at(cluster, px)?;
        let (left, top, right, bottom) = ink_box(&images);
        let (ink_w, ink_h) = ((right - left).max(1), (bottom - top).max(1));
        px *= (box_width as f32 / ink_w as f32).min(max_height as f32 / ink_h as f32);
        // Rasterising can round the ink a pixel past the exact scale: shrink until it fits.
        for _ in 0..8 {
            images = self.icon_at(cluster, px.max(1.0))?;
            let (left, top, right, bottom) = ink_box(&images);
            if (right - left <= box_width && bottom - top <= max_height) || px <= 1.0 {
                break;
            }
            px -= 1.0;
        }
        self.shaper.set_metrics(Metrics::new(self.font_px, line_px));
        let (left, top, right, bottom) = ink_box(&images);
        let dx = (full_width - (right - left)) / 2 - left;
        let dy = (height - (bottom - top)) / 2 - top;
        Some(
            images
                .into_iter()
                .filter_map(|mut image| {
                    image.left += dx;
                    image.top += dy;
                    crop(image, full_width, height)
                })
                .collect(),
        )
    }

    /// The icon cluster shaped from the bundled face at `px` pixels per em; `None` when the face
    /// does not hold it.
    fn icon_at(&mut self, cluster: &str, px: f32) -> Option<Vec<GlyphImage>> {
        self.shaper.set_metrics(Metrics::new(px, px));
        let (images, own) = self.shape(cluster, crate::icons::FAMILY, GlyphStyle::default());
        if own && !images.is_empty() {
            return Some(images);
        }
        let line_px = (self.font_px * self.config.line_height).round().max(1.0);
        self.shaper.set_metrics(Metrics::new(self.font_px, line_px));
        None
    }

    /// The images of `cluster` shaped in `family`, and whether every glyph came from that family
    /// (the shaper substitutes another font for characters the family lacks).
    fn shape(&mut self, cluster: &str, family: &str, style: GlyphStyle) -> (Vec<GlyphImage>, bool) {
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
            .flat_map(|run| run.glyphs.iter())
            .map(|g| (g.physical((0.0, 0.0), 1.0), g.font_id))
            .collect();
        let db = self.system.db();
        let own = glyphs.iter().all(|(_, id)| {
            db.face(*id).is_some_and(|f| {
                f.families
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(family))
            })
        });
        let baseline = self.metrics.baseline;
        let images = glyphs
            .into_iter()
            .filter_map(|(glyph, _)| {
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
            .collect();
        (images, own)
    }

    /// Box-drawing, block and powerline glyphs join their neighbours only if they reach the cell
    /// edges. Their font draws them to its own line box (the full block); an edge within
    /// [`EDGE_SLACK`] of that box is carried on to the cell edge by repeating its outermost solid
    /// row, which these glyphs keep the same up to the edge. The other rows stay where they are,
    /// so the arms of junctions keep to the rows of the lines they join.
    fn reach_cell_edges(&self, cluster: &str, mut images: Vec<GlyphImage>) -> Vec<GlyphImage> {
        let mut chars = cluster.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return images;
        };
        // The diagonals cannot be carried on by repeating a row.
        if !matches!(c, '\u{2500}'..='\u{259F}' | '\u{E0B0}'..='\u{E0BF}')
            || matches!(c, '\u{2571}'..='\u{2573}')
        {
            return images;
        }
        let baseline = self.metrics.baseline;
        let height = self.metrics.height as i32;
        let (box_top, box_bottom) = self.line_box;
        for image in images.iter_mut().filter(|i| !i.color && i.height > 0) {
            let width = image.width as usize;
            if width == 0 {
                continue;
            }
            let mut rows: Vec<Vec<u8>> =
                image.data.chunks_exact(width).map(<[u8]>::to_vec).collect();
            let mut top = image.top;
            if top - baseline <= box_top.saturating_add(EDGE_SLACK) {
                // Faint rows at the edge (the box edge falls inside a pixel) take the solid row.
                let solid = solid_edge(rows.iter());
                let edge = rows[solid].clone();
                rows[..solid].fill(edge.clone());
                let above = top.max(0) as usize;
                rows.splice(0..0, std::iter::repeat_n(edge, above));
                top = top.min(0);
            }
            let bottom = top + rows.len() as i32;
            if bottom - baseline >= box_bottom.saturating_sub(EDGE_SLACK) {
                let solid = rows.len() - 1 - solid_edge(rows.iter().rev());
                let edge = rows[solid].clone();
                rows[solid..].fill(edge.clone());
                let below = (height - bottom).max(0) as usize;
                rows.extend(std::iter::repeat_n(edge, below));
            }
            image.top = top;
            image.height = rows.len() as u32;
            image.data = rows.concat();
        }
        images
    }

    /// The arms of a heavy junction or corner (┏ ┳ ┣ ╋ ...) take the pixels of the heavy line
    /// (━) they join, column by column, so a font that rounds the line and the junction to
    /// different rows does not leave a step. The vertical stem (┃) keeps its own pixels.
    fn snap_heavy_arms(
        &mut self,
        cluster: &str,
        style: GlyphStyle,
        mut images: Vec<GlyphImage>,
    ) -> Vec<GlyphImage> {
        let mut chars = cluster.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return images;
        };
        if !matches!(
            c,
            '\u{250F}'
                | '\u{2513}'
                | '\u{2517}'
                | '\u{251B}'
                | '\u{2523}'
                | '\u{252B}'
                | '\u{2533}'
                | '\u{253B}'
                | '\u{254B}'
        ) {
            return images;
        }
        let family = self.family.clone();
        let (line, _) = self.shape("\u{2501}", &family, style);
        let line = self.reach_cell_edges("\u{2501}", line);
        let (stem, _) = self.shape("\u{2503}", &family, style);
        let stem_columns: Vec<i32> = stem
            .iter()
            .filter(|i| !i.color)
            .flat_map(|i| {
                (0..i.width as usize)
                    .filter(move |&x| {
                        (0..i.height as usize).any(|y| i.data[y * i.width as usize + x] > 0)
                    })
                    .map(move |x| i.left + x as i32)
            })
            .collect();
        let (Some(&stem_left), Some(&stem_right)) =
            (stem_columns.iter().min(), stem_columns.iter().max())
        else {
            return images;
        };
        let line_alpha = |x: i32, y: i32| -> u8 {
            line.iter()
                .filter(|i| !i.color)
                .find_map(|i| {
                    let (cx, cy) = (x - i.left, y - i.top);
                    ((0..i.width as i32).contains(&cx) && (0..i.height as i32).contains(&cy))
                        .then(|| i.data[cy as usize * i.width as usize + cx as usize])
                })
                .unwrap_or(0)
        };
        for image in images.iter_mut().filter(|i| !i.color && i.width > 0) {
            let width = image.width as usize;
            for cx in 0..width {
                let x = image.left + cx as i32;
                if (stem_left..=stem_right).contains(&x) {
                    continue;
                }
                let inked = (0..image.height as usize).any(|y| image.data[y * width + cx] > 0);
                if !inked {
                    continue;
                }
                for y in 0..image.height as usize {
                    image.data[y * width + cx] = line_alpha(x, image.top + y as i32);
                }
            }
        }
        images
    }

    /// Families tried for a cluster the configured one cannot keep in its cells: the installed
    /// monospace candidates, then the other monospaced families by name, at most
    /// [`MAX_FALLBACKS`].
    fn fallback_families(&self) -> Vec<String> {
        let db = self.system.db();
        let installed: Vec<&str> = MONOSPACE_CANDIDATES
            .iter()
            .copied()
            .filter(|name| {
                db.faces()
                    .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
            })
            .collect();
        let monospaced = db
            .faces()
            .filter(|f| f.monospaced)
            .filter(|f| !f.families.iter().any(|(n, _)| n == crate::icons::FAMILY))
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()));
        order_fallbacks(&self.family, &installed, monospaced)
    }

    /// Ink extent, relative to the baseline as (top, bottom), of the tallest and deepest letters
    /// the configured family draws itself: what the cell must hold so none of them is clipped.
    /// Letters the shaper takes from another font are left out (D86).
    fn probe_ink(&mut self) -> (i32, i32) {
        let saved = self.metrics.baseline;
        self.metrics.baseline = 0;
        let family = self.family.clone();
        let (block, _) = self.shape("\u{2588}", &family, GlyphStyle::default());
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
            let (images, own) = self.shape(c.encode_utf8(&mut buf), &family, GlyphStyle::default());
            if own && !images.is_empty() {
                let (t, b) = vertical_ink(&images);
                top = top.min(t);
                bottom = bottom.max(b);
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

/// Moves a cluster whose ink is no wider than the cell but leans out of it back inside, so the
/// cell clip drops nothing; wider ink is left as it is.
fn shift_into_cell(mut images: Vec<GlyphImage>, box_width: i32) -> Vec<GlyphImage> {
    let (Some(left), Some(right)) = (
        images.iter().map(|i| i.left).min(),
        images.iter().map(|i| i.left + i.width as i32).max(),
    ) else {
        return images;
    };
    if (left >= 0 && right <= box_width) || right - left > box_width {
        return images;
    }
    let dx = if left < 0 { -left } else { box_width - right };
    for image in &mut images {
        image.left += dx;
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

/// `to` units resampled from `from` units of `unit` bytes each by area averaging, so a narrowed
/// or squashed stroke keeps its coverage instead of losing whole columns or rows.
fn resample(data: &[u8], from: usize, to: usize, unit: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(to * unit);
    if from == 0 {
        out.resize(to * unit, 0);
        return out;
    }
    for x in 0..to {
        // Source span of this unit in 1/`to` source units.
        let (start, end) = (x * from, (x + 1) * from);
        for c in 0..unit {
            let mut sum = 0;
            for sx in start / to..end.div_ceil(to) {
                let lo = start.max(sx * to);
                let hi = end.min((sx + 1) * to);
                sum += usize::from(data[sx * unit + c]) * (hi - lo);
            }
            out.push(((sum + from / 2) / from).min(255) as u8);
        }
    }
    out
}

/// Rows of `from` pixels (each `channels` bytes) narrowed to `to` pixels.
fn narrow(data: &[u8], from: usize, to: usize, channels: usize) -> Vec<u8> {
    let stride = from * channels;
    data.chunks_exact(stride.max(1))
        .take(data.len().checked_div(stride).unwrap_or(0))
        .flat_map(|row| resample(row, from, to, channels))
        .collect()
}

/// The part of `image` inside a `width` × `height` box at the origin, so an empty border of the
/// rasterised image does not reach past the cell; `None` when nothing is left.
fn crop(image: GlyphImage, width: i32, height: i32) -> Option<GlyphImage> {
    let (x0, y0) = (image.left.max(0), image.top.max(0));
    let x1 = (image.left + image.width as i32).min(width);
    let y1 = (image.top + image.height as i32).min(height);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    if (x0, y0, x1, y1)
        == (
            image.left,
            image.top,
            image.left + image.width as i32,
            image.top + image.height as i32,
        )
    {
        return Some(image);
    }
    let unit = if image.color { 4 } else { 1 };
    let stride = image.width as usize * unit;
    let (from, to) = (
        (x0 - image.left) as usize * unit,
        (x1 - image.left) as usize * unit,
    );
    let data = (y0 - image.top..y1 - image.top)
        .flat_map(|row| {
            let start = row as usize * stride;
            image.data[start + from..start + to].iter().copied()
        })
        .collect();
    Some(GlyphImage {
        left: x0,
        top: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        color: image.color,
        data,
    })
}

/// (left, top, right, bottom) of the pixels with any coverage, right and bottom exclusive; the
/// image boxes when nothing is inked.
fn ink_box(images: &[GlyphImage]) -> (i32, i32, i32, i32) {
    let mut found: Option<(i32, i32, i32, i32)> = None;
    for image in images {
        let channels = if image.color { 4 } else { 1 };
        let width = image.width as usize;
        for (i, px) in image.data.chunks_exact(channels).enumerate() {
            if px[channels - 1] == 0 {
                continue;
            }
            let x = image.left + (i % width) as i32;
            let y = image.top + (i / width) as i32;
            found = Some(found.map_or((x, y, x + 1, y + 1), |(l, t, r, b)| {
                (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1))
            }));
        }
    }
    found.unwrap_or_else(|| {
        let (top, bottom) = vertical_ink(images);
        let left = images.iter().map(|i| i.left).min().unwrap_or(0);
        let right = images
            .iter()
            .map(|i| i.left + i.width as i32)
            .max()
            .unwrap_or(0);
        (left, top, right, bottom)
    })
}

/// (top, bottom) of the ink of some images, in their own coordinates.
fn vertical_ink(images: &[GlyphImage]) -> (i32, i32) {
    let top = images.iter().map(|i| i.top).min().unwrap_or(0);
    let bottom = images
        .iter()
        .map(|i| i.top + i.height as i32)
        .max()
        .unwrap_or(0);
    (top, bottom)
}

/// D86: a letter from a fallback family (or with stacked stray marks) is taller or placed higher
/// than the cell, which is sized from the configured family: it is moved into the cell, and
/// squashed into it when it is taller than the whole cell, so the clip cuts nothing.
fn fit_height(mut images: Vec<GlyphImage>, height: i32) -> Vec<GlyphImage> {
    let (top, bottom) = vertical_ink(&images);
    if images.is_empty() || height <= 0 || (top >= 0 && bottom <= height) {
        return images;
    }
    let ink = bottom - top;
    if ink <= height {
        let dy = if top < 0 { -top } else { height - bottom };
        for image in &mut images {
            image.top += dy;
        }
        return images;
    }
    for image in &mut images {
        let y0 = (image.top - top) * height / ink;
        let y1 = ((image.top + image.height as i32 - top) * height + ink - 1) / ink;
        let rows = (y1 - y0).max(1) as usize;
        let stride = image.width as usize * if image.color { 4 } else { 1 };
        image.data = resample(&image.data, image.height as usize, rows, stride);
        image.top = y0;
        image.height = rows as u32;
    }
    images
}

/// 1 when the edge row (the first of `rows`) is fainter than the row next to it, because the end of
/// the stroke falls inside that pixel; else 0.
fn solid_edge<'a>(mut rows: impl Iterator<Item = &'a Vec<u8>>) -> usize {
    let coverage = |row: &Vec<u8>| row.iter().map(|&a| u32::from(a)).sum::<u32>();
    match (rows.next(), rows.next()) {
        (Some(edge), Some(next)) => usize::from(coverage(edge) < coverage(next)),
        _ => 0,
    }
}

/// The fallback families in a fixed order: the installed known `candidates`, then the other
/// monospaced families sorted by name (font directories list them in no fixed order), without
/// the configured family and duplicates, at most [`MAX_FALLBACKS`].
fn order_fallbacks(
    family: &str,
    candidates: &[&str],
    monospaced: impl Iterator<Item = String>,
) -> Vec<String> {
    let mut others: Vec<String> = monospaced.collect();
    others.sort_unstable();
    let (preferred, rest): (Vec<String>, Vec<String>) = candidates
        .iter()
        .map(|name| (*name).to_owned())
        .partition(|name| FALLBACK_FIRST.iter().any(|f| f.eq_ignore_ascii_case(name)));
    let mut families: Vec<String> = Vec::new();
    for name in preferred.into_iter().chain(rest).chain(others) {
        if families.len() == MAX_FALLBACKS {
            break;
        }
        if !name.eq_ignore_ascii_case(family)
            && !families.iter().any(|f| f.eq_ignore_ascii_case(&name))
        {
            families.push(name);
        }
    }
    families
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
    db.load_font_data(crate::icons::FONT.to_vec());
    for face in BUNDLED_FACES {
        db.load_font_data(face.to_vec());
    }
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
                set.cached_glyphs() <= 8 + 128 * 8,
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

    /// An empty family is the bundled JetBrains Mono, whatever the system monospace font is, and
    /// all four of its faces are embedded.
    #[test]
    fn the_default_family_is_the_bundled_jetbrains_mono() {
        let set = set();
        assert_eq!(set.family(), "JetBrains Mono");
        let faces: Vec<_> = set
            .system
            .db()
            .faces()
            .filter(|f| f.families.iter().any(|(n, _)| n == "JetBrains Mono"))
            .map(|f| (f.weight, f.style))
            .collect();
        for want in [
            (fontdb::Weight::NORMAL, fontdb::Style::Normal),
            (fontdb::Weight::BOLD, fontdb::Style::Normal),
            (fontdb::Weight::NORMAL, fontdb::Style::Italic),
            (fontdb::Weight::BOLD, fontdb::Style::Italic),
        ] {
            assert!(faces.contains(&want), "{want:?} in {faces:?}");
        }
    }

    /// A system family (not the bundled one) keeps every Vietnamese letter inside its cell
    /// vertically at tight line heights; skipped when only the bundled fonts are installed.
    #[test]
    fn a_system_family_keeps_vietnamese_letters_inside_the_cell() {
        let mut set = set();
        let Some(other) = set
            .system
            .db()
            .faces()
            .filter(|f| f.monospaced)
            .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
            .find(|n| n != "JetBrains Mono" && n != crate::icons::FAMILY)
        else {
            return;
        };
        let mut cut = Vec::new();
        for size_pt in [9.0, 12.0, 20.0] {
            for line_height in [1.0, 1.2] {
                let config = FontConfig {
                    family: Some(other.clone()),
                    size_pt,
                    line_height,
                    scale: 1.0,
                };
                set.set_config(&config).unwrap();
                let h = set.metrics().height as i32;
                for c in VIETNAMESE.chars() {
                    if let Some((_, t, _, b)) = ink(&mut set, &c.to_string(), GlyphStyle::default())
                        && (t < 0 || b > h)
                    {
                        cut.push(format!(
                            "{other} {size_pt}pt x{line_height} {c}: {t}..{b} in {h}"
                        ));
                    }
                }
            }
        }
        assert!(cut.is_empty(), "{} cut:\n{}", cut.len(), cut.join("\n"));
    }

    /// A configured family still wins over the bundled one, and the icon font keeps drawing.
    #[test]
    fn a_configured_family_wins_over_the_bundled_one() {
        let mut set = set();
        let other = set
            .system
            .db()
            .faces()
            .filter(|f| f.monospaced)
            .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
            .find(|n| n != "JetBrains Mono" && n != crate::icons::FAMILY);
        let Some(other) = other else { return };
        let config = FontConfig {
            family: Some(other.clone()),
            ..set.config().clone()
        };
        set.set_config(&config).unwrap();
        assert_eq!(set.family(), other);
        let config = FontConfig {
            family: None,
            ..config
        };
        set.set_config(&config).unwrap();
        assert_eq!(set.family(), "JetBrains Mono");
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

    /// Every accepted line height from the smallest to the largest.
    const LINE_HEIGHTS: [f32; 7] = [0.5, 0.8, 1.0, 1.2, 1.5, 2.0, 4.0];

    /// Box-drawing and block glyphs reach the top and bottom edges of the cell with solid ink at
    /// every size and line height, so borders and half-block graphics join up across rows.
    #[test]
    fn box_and_block_glyphs_touch_the_cell_edges() {
        let mut set = set();
        let mut gaps = Vec::new();
        for size_pt in SIZES {
            for line_height in LINE_HEIGHTS {
                set.set_config(&FontConfig {
                    size_pt,
                    line_height,
                    ..FontConfig::default()
                })
                .unwrap();
                let (w, h) = (set.metrics().width as i32, set.metrics().height as i32);
                // (glyph, reaches the top, reaches the bottom)
                for (c, up, down) in [
                    ("│", true, true),
                    ("█", true, true),
                    ("┃", true, true),
                    ("║", true, true),
                    ("├", true, true),
                    ("┼", true, true),
                    ("╠", true, true),
                    ("▀", true, false),
                    ("▄", false, true),
                    ("┌", false, true),
                    ("└", true, false),
                ] {
                    let rows = ink_rows(&mut set, c, 0, w);
                    let (t, b) = (
                        rows.first().copied().unwrap_or(h),
                        rows.last().map_or(0, |r| r + 1),
                    );
                    if (up && t > 0) || (down && b < h) {
                        gaps.push(format!("{size_pt}pt x{line_height} {c}: {t}..{b} in {h}"));
                    }
                }
            }
        }
        assert!(gaps.is_empty(), "{}", gaps.join("\n"));
    }

    /// Rows of the cell (clipped to it) where a glyph has solid ink in columns `x0..x1`.
    fn ink_rows(set: &mut FontSet, cluster: &str, x0: i32, x1: i32) -> Vec<i32> {
        let h = set.metrics().height as i32;
        let mut rows = std::collections::BTreeSet::new();
        for image in set.glyph(cluster, GlyphStyle::default()) {
            let width = image.width as i32;
            for y in 0..image.height as i32 {
                let row = image.top + y;
                let solid = (0..width).any(|x| {
                    (x0..x1).contains(&(image.left + x))
                        && image.data[(y * width + x) as usize] > 100
                });
                if solid && (0..h).contains(&row) {
                    rows.insert(row);
                }
            }
        }
        rows.into_iter().collect()
    }

    /// The arms of box junctions and corners sit on the same rows as the lines they join, at
    /// every size and line height, so tree views and tables draw without steps.
    #[test]
    fn box_junction_arms_line_up_with_the_lines() {
        let mut set = set();
        let mut steps = Vec::new();
        for size_pt in SIZES {
            for line_height in LINE_HEIGHTS {
                set.set_config(&FontConfig {
                    size_pt,
                    line_height,
                    ..FontConfig::default()
                })
                .unwrap();
                let w = set.metrics().width as i32;
                // (line, junction, column the junction's arm is compared in)
                for (line, junction, x) in [
                    ("─", "├", w - 1),
                    ("─", "┼", w - 1),
                    ("─", "┌", w - 1),
                    ("─", "└", w - 1),
                    ("─", "┤", 0),
                    ("─", "┐", 0),
                    ("═", "╠", w - 1),
                    ("═", "╣", 0),
                    ("━", "┣", w - 1),
                    ("━", "╋", w - 1),
                    ("━", "┏", w - 1),
                    ("━", "┗", w - 1),
                    ("━", "┳", w - 1),
                    ("━", "┻", w - 1),
                    ("━", "┫", 0),
                    ("━", "┓", 0),
                    ("━", "┛", 0),
                ] {
                    let a = ink_rows(&mut set, line, x, x + 1);
                    let b = ink_rows(&mut set, junction, x, x + 1);
                    if a != b {
                        steps.push(format!(
                            "{size_pt}pt x{line_height}: {line}{a:?} vs {junction}{b:?}"
                        ));
                    }
                }
            }
        }
        assert!(
            steps.is_empty(),
            "{} steps:\n{}",
            steps.len(),
            steps.join("\n")
        );
    }

    /// D86: the cell is sized from the configured family alone; installed fallback families
    /// (which draw letters the configured one lacks, some much taller) never change it.
    #[test]
    fn fallback_families_never_change_the_cell_size() {
        let full = system_database();
        let family = set().family().to_owned();
        let mut alone = fontdb::Database::new();
        for face in full.faces() {
            if face.families.iter().any(|(n, _)| *n == family) {
                alone.load_font_source(face.source.clone());
            }
        }
        alone.set_monospace_family(family.clone());
        let config = |size_pt, line_height| FontConfig {
            family: Some(family.clone()),
            size_pt,
            line_height,
            scale: 1.0,
        };
        let (mut with, err) = FontSet::with_font_system(
            FontSystem::new_with_locale_and_db("en-US".into(), full),
            &config(11.0, 1.2),
        );
        assert_eq!(err, None);
        let (mut without, err) = FontSet::with_font_system(
            FontSystem::new_with_locale_and_db("en-US".into(), alone),
            &config(11.0, 1.2),
        );
        assert_eq!(err, None);
        assert!(without.fallbacks.is_empty(), "{:?}", without.fallbacks);
        for size_pt in SIZES {
            for line_height in [0.8, 1.0, 1.2, 1.5] {
                with.set_config(&config(size_pt, line_height)).unwrap();
                without.set_config(&config(size_pt, line_height)).unwrap();
                assert_eq!(
                    with.metrics(),
                    without.metrics(),
                    "{size_pt}pt x{line_height}"
                );
            }
        }
    }

    /// A fallback letter taller than the cell is moved into it, and squashed into it when it is
    /// taller than the whole cell, so the cell never has to grow for it.
    #[test]
    fn tall_fallback_letters_are_fitted_into_the_cell_height() {
        let shifted = fit_height(vec![mask(0, -2, 5, 6), mask(1, 3, 2, 2)], 10);
        assert_eq!((shifted[0].top, shifted[1].top), (0, 5));
        let inside = fit_height(vec![mask(0, 1, 5, 6)], 10);
        assert_eq!(inside[0].top, 1, "a letter inside the cell stays");
        let squashed = fit_height(vec![mask(0, -4, 3, 8), mask(0, 4, 3, 8)], 8);
        assert_eq!(
            squashed
                .iter()
                .map(|i| (i.top, i.height))
                .collect::<Vec<_>>(),
            vec![(0, 4), (4, 4)]
        );
        assert!(squashed.iter().all(|i| i.data.len() == 3 * 4));
        assert!(squashed.iter().all(|i| i.data.iter().all(|&a| a == 255)));
    }

    /// A letter several fallback families can draw comes from the one closest in weight to the
    /// primary: Liberation Mono before Noto Sans Mono, whatever the candidate list order.
    #[test]
    fn fallback_order_prefers_liberation_mono_over_noto() {
        let installed = ["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"];
        let order = order_fallbacks("DejaVu Sans Mono", &installed, std::iter::empty());
        assert_eq!(order, vec!["Liberation Mono", "Noto Sans Mono"]);
    }

    /// Fallbacks come in a fixed order: the known monospace candidates first, then the other
    /// monospaced families sorted by name, whatever order the font directories list them in.
    #[test]
    fn fallback_order_does_not_depend_on_the_font_load_order() {
        let order = |others: &[&str]| {
            order_fallbacks(
                "DejaVu Sans Mono",
                &["DejaVu Sans Mono", "Liberation Mono"],
                others.iter().map(|s| (*s).to_owned()),
            )
        };
        let a = order(&["Zed Mono", "Fira Mono", "liberation mono", "Fira Mono"]);
        let b = order(&["Fira Mono", "Zed Mono", "Fira Mono"]);
        assert_eq!(a, vec!["Liberation Mono", "Fira Mono", "Zed Mono"]);
        assert_eq!(a, b);
        let many: Vec<String> = (0..20).rev().map(|i| format!("Mono {i:02}")).collect();
        let capped = order_fallbacks("X", &[], many.into_iter());
        assert_eq!(capped.len(), MAX_FALLBACKS);
        assert_eq!(capped[0], "Mono 00");
    }

    /// A cluster drawn into two cells (a forced-width cell) is fitted into two cells, so a wide
    /// fallback letter keeps its shape instead of being narrowed into one.
    #[test]
    fn a_cluster_asked_for_two_cells_is_fitted_into_two_cells() {
        let mut set = set();
        let w = set.metrics().width as i32;
        for c in VIETNAMESE.chars() {
            let cluster = c.to_string();
            let style = GlyphStyle::default();
            let ink_of = |images: &[GlyphImage]| {
                let left = images.iter().map(|i| i.left).min().unwrap_or(0);
                let right = images
                    .iter()
                    .map(|i| i.left + i.width as i32)
                    .max()
                    .unwrap_or(0);
                (left, right)
            };
            let (l1, r1) = ink_of(set.glyph_in(&cluster, style, 1));
            let (l2, r2) = ink_of(set.glyph_in(&cluster, style, 2));
            assert!(l2 >= -1 && r2 <= 2 * w + 1, "{c}: {l2}..{r2} in {}", 2 * w);
            assert!(r2 - l2 >= r1 - l1, "{c}: not narrower in two cells");
        }
        // The narrowing into one cell is what two cells avoid.
        let wide = vec![mask(1, 0, 12, 3)];
        assert_eq!(fit_width(wide.clone(), 11)[0].width, 11);
        assert_eq!(fit_width(wide, 22)[0].width, 12);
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

#[cfg(test)]
mod icon_tests {
    use super::*;
    use crate::icons;

    fn config() -> FontConfig {
        FontConfig {
            scale: 1.0,
            ..FontConfig::default()
        }
    }

    /// The installed fonts without any copy of the icon family, plus the bundled face when asked.
    fn without_installed_icons(bundled: bool) -> FontSystem {
        let mut db = fontdb::Database::new();
        for face in system_database().faces() {
            if !face.families.iter().any(|(n, _)| n == icons::FAMILY) {
                db.load_font_source(face.source.clone());
            }
        }
        if bundled {
            db.load_font_data(icons::FONT.to_vec());
        }
        FontSystem::new_with_locale_and_db("en-US".into(), db)
    }

    #[test]
    fn the_window_loads_the_bundled_icon_face() {
        let db = system_database();
        assert!(db.faces().any(|f| {
            matches!(f.source, fontdb::Source::Binary(_))
                && f.families.iter().any(|(n, _)| n == icons::FAMILY)
        }));
    }

    /// [`ink_box`] of some images; `None` when nothing is inked.
    fn inked_box(images: &[GlyphImage]) -> Option<(i32, i32, i32, i32)> {
        images
            .iter()
            .any(|i| i.data.iter().any(|&a| a > 0))
            .then(|| ink_box(images))
    }

    /// Width over height of the ink as the spread of its coverage, sqrt(var x / var y). Coverage is
    /// the outline convolved with a one-pixel box, which keeps the centre and adds 1/12 px² to each
    /// variance whatever the subpixel phase; taking that off leaves the outline's own spread, so a
    /// glyph a few pixels tall is measured as truly as a large one.
    fn aspect(images: &[GlyphImage]) -> f32 {
        let (mut sum, mut sx, mut sy, mut sxx, mut syy) = (0.0f64, 0.0, 0.0, 0.0, 0.0);
        for image in images {
            let width = image.width as usize;
            for (i, &a) in image.data.iter().enumerate() {
                let a = f64::from(a);
                let x = f64::from(image.left) + (i % width) as f64 + 0.5;
                let y = f64::from(image.top) + (i / width) as f64 + 0.5;
                sum += a;
                sx += a * x;
                sy += a * y;
                sxx += a * x * x;
                syy += a * y * y;
            }
        }
        let var = |s: f64, ss: f64| ss / sum - (s / sum).powi(2) - 1.0 / 12.0;
        (var(sx, sxx) / var(sy, syy)).sqrt() as f32
    }

    /// Width over height of the icon's outline, shaped large enough that pixels do not matter.
    fn outline_aspect(set: &mut FontSet, cluster: &str) -> f32 {
        set.shaper.set_metrics(Metrics::new(400.0, 400.0));
        let (images, own) = set.shape(cluster, icons::FAMILY, GlyphStyle::default());
        assert!(own, "{cluster:?} is not drawn from the icon face");
        let line_px = (set.font_px * set.config.line_height).round().max(1.0);
        set.shaper.set_metrics(Metrics::new(set.font_px, line_px));
        aspect(&images)
    }

    fn icon_sets() -> impl Iterator<Item = FontSet> {
        [1.0, 1.5, 2.0].into_iter().map(|scale| {
            let (set, err) = FontSet::with_font_system(
                without_installed_icons(true),
                &FontConfig { scale, ..config() },
            );
            assert_eq!(err, None);
            set
        })
    }

    #[test]
    fn every_icon_draws_ink_inside_one_cell() {
        for mut set in icon_sets() {
            let m = set.metrics();
            for (name, ch) in icons::ALL {
                let images = set.glyph(&ch.to_string(), GlyphStyle::default());
                assert!(!images.is_empty(), "{name} draws nothing");
                let (top, bottom) = vertical_ink(images);
                let left = images.iter().map(|i| i.left).min().unwrap();
                let right = images
                    .iter()
                    .map(|i| i.left + i.width as i32)
                    .max()
                    .unwrap();
                assert!(
                    left >= 0 && right <= m.width as i32,
                    "{name}: x {left}..{right} in {}",
                    m.width
                );
                assert!(
                    top >= 0 && bottom <= m.height as i32,
                    "{name}: y {top}..{bottom} in {}",
                    m.height
                );
                let (l, t, r, b) = inked_box(images).unwrap_or_else(|| panic!("{name} is blank"));
                assert!(
                    (l + r - m.width as i32).abs() <= 1,
                    "{name}: ink x {l}..{r} is not centred in {}",
                    m.width
                );
                assert!(
                    (t + b - m.height as i32).abs() <= 1,
                    "{name}: ink y {t}..{b} is not centred in {}",
                    m.height
                );
            }
        }
    }

    #[test]
    fn every_icon_keeps_the_aspect_of_its_outline() {
        for mut set in icon_sets() {
            for (name, ch) in icons::ALL {
                let cluster = ch.to_string();
                let drawn = aspect(set.glyph(&cluster, GlyphStyle::default()));
                let own = outline_aspect(&mut set, &cluster);
                assert!(
                    (drawn / own - 1.0).abs() <= 0.15,
                    "{name}: ink aspect {drawn:.2}, outline {own:.2}"
                );
            }
        }
    }

    #[test]
    fn no_icon_inks_the_top_or_bottom_row_of_its_cell() {
        for mut set in icon_sets() {
            let m = set.metrics();
            for (name, ch) in icons::ALL {
                let (_, t, _, b) = inked_box(set.glyph(&ch.to_string(), GlyphStyle::default()))
                    .unwrap_or_else(|| panic!("{name} is blank"));
                assert!(
                    t >= 1 && b < m.height as i32,
                    "{name}: ink rows {t}..{b} touch the clip of a {} px cell",
                    m.height
                );
            }
        }
    }

    /// Scaling keeps the outline's aspect, so an icon reaches only one side of its box: the cell
    /// width for a wide glyph, 0.9 of the cell height for a tall one. A pixel of slack covers
    /// rounding and the antialiased edge.
    #[test]
    fn every_icon_fills_the_cell_side_that_limits_a_uniform_scale() {
        for mut set in icon_sets() {
            let m = set.metrics();
            for (name, ch) in icons::ALL {
                let (l, t, r, b) = inked_box(set.glyph(&ch.to_string(), GlyphStyle::default()))
                    .unwrap_or_else(|| panic!("{name} is blank"));
                let full_width = r - l >= m.width as i32 - 2;
                let full_height = (b - t) as f32 >= ICON_HEIGHT * m.height as f32 - 2.0;
                assert!(
                    full_width || full_height,
                    "{name}: ink {}x{} in a {}x{} cell",
                    r - l,
                    b - t,
                    m.width,
                    m.height
                );
            }
        }
    }

    /// An icon forced into two cells leaves clear space before the name in the next cell: its ink
    /// stays off the last pixel columns of the two cells, centred, and is not shrunk much.
    #[test]
    fn a_two_cell_icon_leaves_a_gap_before_the_name() {
        for mut set in icon_sets() {
            let w = set.metrics().width as i32;
            for (name, ch) in icons::ALL {
                let cluster = ch.to_string();
                let one = inked_box(set.glyph_in(&cluster, GlyphStyle::default(), 1)).unwrap();
                let (l, _, r, _) = inked_box(set.glyph_in(&cluster, GlyphStyle::default(), 2))
                    .unwrap_or_else(|| panic!("{name} is blank"));
                assert!(
                    r <= 2 * w - w / 2 + 1,
                    "{name}: ink x {l}..{r} reaches the last columns of {} px",
                    2 * w
                );
                assert!(l >= w / 2 - 1, "{name}: ink starts at {l}");
                assert!(
                    (r - l) * 4 >= (one.2 - one.0) * 3,
                    "{name}: two-cell ink {} px is much smaller than one-cell {} px",
                    r - l,
                    one.2 - one.0
                );
            }
        }
    }

    #[test]
    fn the_icon_face_does_not_change_how_text_is_drawn() {
        let (mut with, _) = FontSet::new(&config());
        let family = with.family().to_owned();
        let mut db = fontdb::Database::new();
        for face in system_database().faces() {
            if !face.families.iter().any(|(n, _)| n == icons::FAMILY) {
                db.load_font_source(face.source.clone());
            }
        }
        db.set_monospace_family(family.clone());
        let (mut without, _) = FontSet::with_font_system(
            FontSystem::new_with_locale_and_db("en-US".into(), db),
            &FontConfig {
                family: Some(family),
                ..config()
            },
        );
        assert_eq!(with.metrics(), without.metrics());
        for text in ["a", "M", "g", "ấ", "→", "你"] {
            let key = |images: &[GlyphImage]| -> Vec<_> {
                images
                    .iter()
                    .map(|i| (i.left, i.top, i.width, i.height, i.data.clone()))
                    .collect()
            };
            let a = key(with.glyph(text, GlyphStyle::default()));
            let b = key(without.glyph(text, GlyphStyle::default()));
            assert_eq!(a, b, "{text}");
        }
    }
}
