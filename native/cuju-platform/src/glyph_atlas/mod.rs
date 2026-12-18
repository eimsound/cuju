//! Shared multi-page shelf-packed glyph atlas resolving Clever virtual font sprites into
//! concrete [`MonoSprite`](crate::MonoSprite) (`Alpha8`) and [`PolySprite`](crate::PolySprite) (`Rgba8Premultiplied`) atlas draws.

mod cache;
mod cells;
mod page;
mod resolve;

use std::collections::HashMap;

use cache::{CachedGlyph, GlyphKey};
use page::AtlasPage;

use crate::scene::{
    VIRTUAL_FONT_TEX_BOLD, VIRTUAL_FONT_TEX_MONO_BOLD, VIRTUAL_FONT_TEX_MONO_REGULAR,
    VIRTUAL_FONT_TEX_REGULAR,
};
use crate::types::{MonoAdvances, TextMetrics};

/// Default atlas page edge length in texels (clamped to [`Renderer::max_texture_size`](crate::Renderer::max_texture_size)).
pub const DEFAULT_ATLAS_PAGE_SIZE: u32 = 1024;

/// Bytes of atlas pages past which a frame starts over with empty ones.
const ATLAS_PAGE_BUDGET: usize = 32 << 20;

/// Returns `true` when `texture_id` is a Clever virtual font sentinel.
#[inline]
pub const fn is_virtual_font_texture(texture_id: u32) -> bool {
    matches!(
        texture_id,
        VIRTUAL_FONT_TEX_REGULAR
            | VIRTUAL_FONT_TEX_BOLD
            | VIRTUAL_FONT_TEX_MONO_REGULAR
            | VIRTUAL_FONT_TEX_MONO_BOLD
    )
}

/// Multi-page shelf-packed glyph texture atlas shared by CPU software and Vulkan renderers.
#[derive(Debug)]
pub struct GlyphAtlas {
    default_page_size: u32,
    monochrome_pages: Vec<AtlasPage>,
    color_pages: Vec<AtlasPage>,
    page_budget: usize,
    glyph_cache: HashMap<GlyphKey, CachedGlyph>,
    metrics_cache: HashMap<(u32, u32), TextMetrics>,
    font_family: String,
    monospace_font_family: String,
    system_font_family: String,
    system_monospace_font_family: String,
    regular_font_id: Option<u32>,
    bold_font_id: Option<u32>,
    monospace_regular_font_id: Option<u32>,
    monospace_bold_font_id: Option<u32>,
    monospace_advances: Option<MonoAdvances>,
    bold_advances: Option<Vec<u32>>,
    regular_advances: Option<Vec<u32>>,
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    /// Creates a new empty glyph atlas using [`DEFAULT_ATLAS_PAGE_SIZE`] (`1024x1024`) pages.
    pub fn new() -> Self {
        Self::with_page_size(DEFAULT_ATLAS_PAGE_SIZE)
    }

    /// Creates a new empty glyph atlas with a custom preferred page edge length (clamped to
    /// `renderer.max_texture_size()` upon allocation).
    pub fn with_page_size(page_size: u32) -> Self {
        Self {
            default_page_size: page_size.max(8),
            monochrome_pages: Vec::new(),
            color_pages: Vec::new(),
            page_budget: ATLAS_PAGE_BUDGET,
            glyph_cache: HashMap::new(),
            metrics_cache: HashMap::new(),
            font_family: String::new(),
            monospace_font_family: String::new(),
            system_font_family: String::new(),
            system_monospace_font_family: String::new(),
            regular_font_id: None,
            bold_font_id: None,
            monospace_regular_font_id: None,
            monospace_bold_font_id: None,
            monospace_advances: None,
            bold_advances: None,
            regular_advances: None,
        }
    }

    /// Updates the preferred proportional and monospace font families.
    ///
    /// Returns `true` when either family changed, clearing cached font IDs so subsequent runs
    /// resolve and shape with the updated configuration while reusing already-packed glyphs
    /// (keyed by `font_id`) in existing atlas pages.
    pub fn set_font_config(&mut self, font_family: &str, monospace_font_family: &str) -> bool {
        if self.font_family == font_family && self.monospace_font_family == monospace_font_family {
            return false;
        }
        self.font_family.clear();
        self.font_family.push_str(font_family);
        self.monospace_font_family.clear();
        self.monospace_font_family.push_str(monospace_font_family);
        self.invalidate_fonts();
        true
    }

    /// Updates the desktop's font families, used where the preferred ones are empty or missing.
    ///
    /// Returns `true` when either family changed.
    pub fn set_system_fonts(&mut self, font_family: &str, monospace_font_family: &str) -> bool {
        if self.system_font_family == font_family
            && self.system_monospace_font_family == monospace_font_family
        {
            return false;
        }
        self.system_font_family = font_family.to_owned();
        self.system_monospace_font_family = monospace_font_family.to_owned();
        self.invalidate_fonts();
        true
    }

    /// Forgets resolved fonts and their metrics.
    ///
    /// MUST be called whenever the text system's fonts change.
    pub fn invalidate_fonts(&mut self) {
        self.metrics_cache.clear();
        self.regular_font_id = None;
        self.bold_font_id = None;
        self.monospace_regular_font_id = None;
        self.monospace_bold_font_id = None;
        self.monospace_advances = None;
        self.bold_advances = None;
        self.regular_advances = None;
    }

    /// Currently configured proportional font family (empty string selects system default).
    pub fn font_family(&self) -> &str {
        &self.font_family
    }

    /// Currently configured monospace font family (empty string selects system monospace).
    pub fn mono_font_family(&self) -> &str {
        &self.monospace_font_family
    }

    /// Drops all renderer-owned atlas page handles and cached glyph placements.
    ///
    /// MUST be called whenever the underlying [`Renderer`](crate::Renderer) is dropped or recreated (such as during
    /// `PlatformError::SurfaceLost` swapchain recovery).
    pub fn invalidate_textures(&mut self) {
        self.monochrome_pages.clear();
        self.color_pages.clear();
        self.glyph_cache.clear();
    }

    /// Number of currently allocated monochrome (`Alpha8`) atlas pages.
    pub fn mono_page_count(&self) -> usize {
        self.monochrome_pages.len()
    }

    /// Number of currently allocated color (`Rgba8Premultiplied`) atlas pages.
    pub fn color_page_count(&self) -> usize {
        self.color_pages.len()
    }

    /// Number of cached `(font_id, size_q, glyph_id)` entries.
    pub fn cached_glyph_count(&self) -> usize {
        self.glyph_cache.len()
    }
}

#[cfg(test)]
mod tests;
