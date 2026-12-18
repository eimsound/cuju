//! Shelf packing inside atlas pages and page rollover (pure packing delegated to CleverLang).

use super::GlyphAtlas;
use crate::SurfaceSize;
use crate::clever_ffi::{self, AtlasShelfState};
use crate::traits::Renderer;
use crate::types::{PlatformError, TextureFormat, TextureId};

#[derive(Clone, Debug)]
pub(super) struct AtlasPage {
    texture_id: TextureId,
    state: AtlasShelfState,
}

impl AtlasPage {
    pub(super) fn new(texture_id: TextureId, width: u32, height: u32) -> Self {
        Self {
            texture_id,
            state: clever_ffi::atlas_page_init(width, height),
        }
    }

    pub(super) fn try_alloc(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let result = clever_ffi::atlas_page_try_alloc(self.state, width, height);
        if result.ok == 0 {
            return None;
        }
        self.state.cursorX = result.nextCursorX;
        self.state.cursorY = result.nextCursorY;
        self.state.rowHeight = result.nextRowHeight;
        Some((result.x, result.y))
    }

    fn texels(&self) -> usize {
        self.state.width as usize * self.state.height as usize
    }

    #[cfg(test)]
    pub(super) fn reset(&mut self) {
        self.state = clever_ffi::atlas_page_reset(self.state);
    }

    #[cfg(test)]
    pub(super) fn glyph_uv(&self, x: u32, y: u32, width: u32, height: u32) -> [f32; 4] {
        clever_ffi::atlas_glyph_uv(x, y, width, height, self.state.width, self.state.height)
    }
}

impl GlyphAtlas {
    /// Bytes of texture memory held by all pages.
    pub(super) fn page_bytes(&self) -> usize {
        let texels = |pages: &[AtlasPage]| pages.iter().map(AtlasPage::texels).sum::<usize>();
        texels(&self.monochrome_pages) + 4 * texels(&self.color_pages)
    }

    /// Drops all pages once they outgrow the budget, as glyphs of sizes that are gone are never
    /// used again. Returns whether it did.
    pub(super) fn trim_pages(&mut self, renderer: &mut dyn Renderer) -> bool {
        if self.page_bytes() <= self.page_budget {
            return false;
        }
        for page in self.monochrome_pages.iter().chain(&self.color_pages) {
            // A page that cannot be released is not used any more either.
            let _ = renderer.destroy_texture(page.texture_id);
        }
        self.invalidate_textures();
        true
    }

    pub(super) fn alloc_atlas_rect(
        &mut self,
        width: u32,
        height: u32,
        is_color: bool,
        renderer: &mut dyn Renderer,
    ) -> Result<Option<(TextureId, u32, u32)>, PlatformError> {
        let maximum_texture_size = renderer.max_texture_size();
        let planned = clever_ffi::atlas_plan_page_size(
            self.default_page_size,
            maximum_texture_size,
            width,
            height,
        );
        if planned.ok == 0 {
            return Ok(None);
        }

        let pages = if is_color {
            &mut self.color_pages
        } else {
            &mut self.monochrome_pages
        };
        for page in pages.iter_mut() {
            if let Some((x, y)) = page.try_alloc(width, height) {
                return Ok(Some((page.texture_id, x, y)));
            }
        }

        let page_width = planned.pageWidth;
        let page_height = planned.pageHeight;
        let format = if is_color {
            TextureFormat::Rgba8Premultiplied
        } else {
            TextureFormat::Alpha8
        };
        let bytes_per_pixel = if is_color { 4usize } else { 1usize };

        let zero_length = (page_width as usize)
            .checked_mul(page_height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(bytes_per_pixel))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("atlas page byte size overflow"))
            })?;
        let texture_id = renderer.create_texture(
            SurfaceSize {
                width: page_width,
                height: page_height,
            },
            format,
            false,
        )?;
        let zeros = vec![0u8; zero_length];
        if let Err(error) =
            renderer.update_texture(texture_id, 0, 0, page_width, page_height, &zeros)
        {
            // No page refers to the texture yet, so nothing else would release it.
            let _ = renderer.destroy_texture(texture_id);
            return Err(error);
        }

        let mut page = AtlasPage::new(texture_id, page_width, page_height);
        let Some((x, y)) = page.try_alloc(width, height) else {
            return Ok(None);
        };
        pages.push(page);
        Ok(Some((texture_id, x, y)))
    }
}
