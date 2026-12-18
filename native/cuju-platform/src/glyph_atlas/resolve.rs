//! Rewrites virtual font sprite runs into concrete atlas sprites and expands damage to match.

use super::cache::{CachedGlyph, quantize_size_px};
use super::cells::{MonoCell, place_clusters};
use super::{ATLAS_PAGE_BUDGET, GlyphAtlas, is_virtual_font_texture};
use crate::clever_ffi;
use crate::scene::{
    ClipRect, DamageRect, MonoSprite, PolySprite, SceneData, VIRTUAL_FONT_TEX_BOLD,
    VIRTUAL_FONT_TEX_MONO_BOLD, VIRTUAL_FONT_TEX_MONO_REGULAR,
};
use crate::traits::{Renderer, TextSystem};
use crate::types::{PlatformError, TextMetrics};

struct VirtualTextRun {
    order: u32,
    clip: u32,
    layer: u32,
    texture_id: u32,
    color: [f32; 4],
    quantized_size: u32,
    size_pixels: f32,
    /// Size the first sprite asked for, before quantization.
    raw_size_pixels: f32,
    origin_x: f32,
    origin_y: f32,
    em_height: f32,
    local_minimum_x: f32,
    local_minimum_y: f32,
    local_maximum_x: f32,
    local_maximum_y: f32,
    text: String,
    /// One cell per code point of a monospace run; empty for proportional runs.
    cells: Vec<MonoCell>,
}

impl GlyphAtlas {
    /// Resolves all virtual font [`MonoSprite`] runs in `scene` by shaping with `text_system`,
    /// rasterizing/packing glyphs into renderer textures, and replacing virtual sprites with
    /// concrete [`MonoSprite`] / [`PolySprite`] draws in place.
    ///
    /// Returns immediately with zero allocations when `scene` contains no virtual font sprites.
    pub fn resolve_scene_glyphs(
        &mut self,
        scene: &mut SceneData,
        text_system: &mut dyn TextSystem,
        renderer: &mut dyn Renderer,
    ) -> Result<(), PlatformError> {
        if !scene
            .monochrome_sprites
            .iter()
            .any(|sprite| is_virtual_font_texture(sprite.texture_id))
        {
            return Ok(());
        }
        // Every sprite of the scene is resolved below, so none can refer to a page dropped here.
        let trimmed = self.trim_pages(renderer);

        let raw_sprites = std::mem::take(&mut scene.monochrome_sprites);
        let mut output = ResolvedSprites {
            clips: &scene.clips,
            monochrome: Vec::with_capacity(raw_sprites.len()),
            polychrome: &mut scene.polychrome_sprites,
            damage_rectangles: &mut scene.damage_rectangles,
        };
        let mut active_run: Option<VirtualTextRun> = None;
        let mut scratch_text = String::with_capacity(64);
        let mut scratch_cells: Vec<MonoCell> = Vec::new();

        for sprite in raw_sprites {
            if !is_virtual_font_texture(sprite.texture_id) {
                if let Some(mut run) = active_run.take() {
                    self.flush_run(&mut run, &mut output, text_system, renderer)?;
                    run.recycle_into(&mut scratch_text, &mut scratch_cells);
                }
                output.monochrome.push(sprite);
                continue;
            }

            let (quantized_size, size_pixels) = quantize_size_px(sprite.source[1]);
            let character = decode_codepoint(sprite.source[0]);

            if let Some(run) = active_run
                .as_mut()
                .filter(|run| run.continues_with(&sprite, quantized_size))
            {
                run.append(&sprite, character);
            } else {
                if let Some(mut run) = active_run.take() {
                    self.flush_run(&mut run, &mut output, text_system, renderer)?;
                    run.recycle_into(&mut scratch_text, &mut scratch_cells);
                }
                active_run = Some(VirtualTextRun::start(
                    &sprite,
                    character,
                    quantized_size,
                    size_pixels,
                    std::mem::take(&mut scratch_text),
                    std::mem::take(&mut scratch_cells),
                ));
            }
        }

        if let Some(mut run) = active_run.take() {
            self.flush_run(&mut run, &mut output, text_system, renderer)?;
        }

        scene.monochrome_sprites = output.monochrome;
        if trimmed {
            self.page_budget = ATLAS_PAGE_BUDGET.max(self.page_bytes().saturating_mul(2));
        }
        Ok(())
    }

    /// Shapes one run, emits its glyph sprites, and grows damage where the glyphs overhang.
    fn flush_run(
        &mut self,
        run: &mut VirtualTextRun,
        output: &mut ResolvedSprites<'_>,
        text_system: &mut dyn TextSystem,
        renderer: &mut dyn Renderer,
    ) -> Result<(), PlatformError> {
        if run.text.is_empty() {
            return Ok(());
        }

        let (bold, monospace) = match run.texture_id {
            VIRTUAL_FONT_TEX_BOLD => (true, false),
            VIRTUAL_FONT_TEX_MONO_REGULAR => (false, true),
            VIRTUAL_FONT_TEX_MONO_BOLD => (true, true),
            _ => (false, false),
        };
        let font_id = self.resolve_font_id(bold, monospace, text_system)?;
        let clip_option = output
            .clips
            .get(run.clip as usize)
            .or_else(|| output.clips.first())
            .copied();
        let Some(transform) = RunTransform::from_clip(clip_option.as_ref()) else {
            return Ok(());
        };
        // Runs carry their size at the window's scale; a viewbox scales them further.
        let window_scale =
            RunTransform::from_clip(output.clips.first()).map_or(1.0, |transform| transform.scale);
        if transform.scale != window_scale {
            (run.quantized_size, run.size_pixels) =
                quantize_size_px(run.raw_size_pixels * transform.scale / window_scale);
        }

        let metrics =
            self.font_metrics_cached(font_id, run.quantized_size, run.size_pixels, text_system)?;
        let baseline_y = run.baseline_y(&metrics, &transform);
        let shaped = text_system.shape_text(font_id, run.size_pixels, &run.text)?;

        let mut pen_x = run.origin_x * transform.scale + transform.translate_x;
        let mut resolved_bounding_box = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];

        let mut clusters = if run.cells.is_empty() {
            Vec::new()
        } else {
            place_clusters(&run.cells, &shaped)
        }
        .into_iter()
        .peekable();
        let mut size = (run.quantized_size, run.size_pixels);
        for (index, glyph) in shaped.iter().enumerate() {
            if let Some(cluster) = clusters.next_if(|cluster| cluster.glyphs.start == index) {
                pen_x = cluster.x * transform.scale + transform.translate_x;
                let advance = shaped[cluster.glyphs]
                    .iter()
                    .map(|glyph| glyph.x_advance)
                    .sum();
                size = run.size_fitting(advance, cluster.width * transform.scale);
            }
            let shrink = size.1 / run.size_pixels;
            let cached = self.get_or_upload_glyph(
                font_id,
                size.0,
                size.1,
                glyph.glyph_id,
                text_system,
                renderer,
            )?;
            if cached.width > 0 && cached.height > 0 && cached.texture_id.is_valid() {
                let destination_x = (pen_x + glyph.x_offset * shrink + cached.left as f32).round();
                let destination_y =
                    (baseline_y - glyph.y_offset * shrink - cached.top as f32).round();
                let destination_width = cached.width as f32;
                let destination_height = cached.height as f32;

                resolved_bounding_box[0] = resolved_bounding_box[0].min(destination_x);
                resolved_bounding_box[1] = resolved_bounding_box[1].min(destination_y);
                resolved_bounding_box[2] =
                    resolved_bounding_box[2].max(destination_x + destination_width);
                resolved_bounding_box[3] =
                    resolved_bounding_box[3].max(destination_y + destination_height);

                output.push_glyph(
                    run,
                    &cached,
                    transform.to_local([
                        destination_x,
                        destination_y,
                        destination_width,
                        destination_height,
                    ]),
                );
            }
            pen_x += glyph.x_advance * shrink;
        }

        output.expand_damage_for_overhang(
            run,
            &transform,
            clip_option.as_ref(),
            resolved_bounding_box,
        );
        Ok(())
    }
}

impl VirtualTextRun {
    fn start(
        sprite: &MonoSprite,
        character: char,
        quantized_size: u32,
        size_pixels: f32,
        mut text: String,
        mut cells: Vec<MonoCell>,
    ) -> Self {
        text.clear();
        cells.clear();
        let bounds_x = finite_or_zero(sprite.bounds[0]);
        let bounds_y = finite_or_zero(sprite.bounds[1]);
        let bounds_width = finite_or_zero(sprite.bounds[2]).max(0.0);
        let bounds_height = finite_or_zero(sprite.bounds[3]).max(0.0);
        let mut run = Self {
            order: sprite.order,
            clip: sprite.clip,
            layer: sprite.layer,
            texture_id: sprite.texture_id,
            color: sprite.color,
            quantized_size,
            size_pixels,
            raw_size_pixels: sprite.source[1],
            origin_x: bounds_x,
            origin_y: bounds_y,
            em_height: bounds_height,
            local_minimum_x: bounds_x,
            local_minimum_y: bounds_y,
            local_maximum_x: bounds_x + bounds_width,
            local_maximum_y: bounds_y + bounds_height,
            text,
            cells,
        };
        run.push_char(character, bounds_x, bounds_width);
        run
    }

    fn recycle_into(mut self, output_text: &mut String, output_cells: &mut Vec<MonoCell>) {
        self.text.clear();
        self.cells.clear();
        *output_text = self.text;
        *output_cells = self.cells;
    }

    fn push_char(&mut self, character: char, x: f32, width: f32) {
        if matches!(
            self.texture_id,
            VIRTUAL_FONT_TEX_MONO_REGULAR | VIRTUAL_FONT_TEX_MONO_BOLD
        ) {
            self.cells.push(MonoCell {
                byte_offset: self.text.len() as u32,
                x,
                width,
            });
        }
        self.text.push(character);
    }

    /// Quantized size at which a cluster of `advance` fits `cell_width`. Cells are snapped to whole
    /// pixels, so only a cluster over a pixel too wide (one from a fallback font) is scaled down.
    fn size_fitting(&self, advance: f32, cell_width: f32) -> (u32, f32) {
        if cell_width <= 0.0 || advance <= cell_width + 1.0 {
            return (self.quantized_size, self.size_pixels);
        }
        quantize_size_px(self.size_pixels * cell_width / advance)
    }

    /// Whether `sprite` is flagged as a continuation and shares this run's style.
    fn continues_with(&self, sprite: &MonoSprite, quantized_size: u32) -> bool {
        sprite.source[3] != 0.0
            && self.clip == sprite.clip
            && self.layer == sprite.layer
            && self.texture_id == sprite.texture_id
            && self.color == sprite.color
            && self.quantized_size == quantized_size
    }

    fn append(&mut self, sprite: &MonoSprite, character: char) {
        self.push_char(
            character,
            finite_or_zero(sprite.bounds[0]),
            finite_or_zero(sprite.bounds[2]).max(0.0),
        );
        if sprite.bounds.iter().all(|value| value.is_finite()) {
            self.local_minimum_x = self.local_minimum_x.min(sprite.bounds[0]);
            self.local_minimum_y = self.local_minimum_y.min(sprite.bounds[1]);
            self.local_maximum_x = self
                .local_maximum_x
                .max(sprite.bounds[0] + sprite.bounds[2]);
            self.local_maximum_y = self
                .local_maximum_y
                .max(sprite.bounds[1] + sprite.bounds[3]);
        }
    }

    /// Pixel-snapped baseline centering the cap height in the run's em box.
    fn baseline_y(&self, metrics: &TextMetrics, transform: &RunTransform) -> f32 {
        clever_ffi::compute_baseline_y(
            self.origin_y,
            self.em_height,
            self.size_pixels,
            metrics.cap_height,
            metrics.ascent,
            transform.scale,
            transform.translate_y,
        )
    }
}

/// Uniform scale and translation from local run coordinates to physical pixels.
struct RunTransform {
    scale: f32,
    translate_x: f32,
    translate_y: f32,
}

impl RunTransform {
    /// Reads the clip transform; `None` when it cannot be inverted or is not finite.
    fn from_clip(clip: Option<&ClipRect>) -> Option<Self> {
        let raw_transform = clip.map_or([1.0, 0.0, 0.0], |clip_rectangle| clip_rectangle.transform);
        let (scale, translate_x, translate_y) = if raw_transform == [0.0, 0.0, 0.0] {
            (1.0, 0.0, 0.0)
        } else {
            (raw_transform[0], raw_transform[1], raw_transform[2])
        };
        if !scale.is_finite()
            || scale <= 0.0
            || !translate_x.is_finite()
            || !translate_y.is_finite()
        {
            return None;
        }
        Some(Self {
            scale,
            translate_x,
            translate_y,
        })
    }

    /// Maps a physical `[x, y, width, height]` rect back to local coordinates.
    fn to_local(&self, [x, y, width, height]: [f32; 4]) -> [f32; 4] {
        if self.scale == 1.0 && self.translate_x == 0.0 && self.translate_y == 0.0 {
            [x, y, width, height]
        } else {
            [
                (x - self.translate_x) / self.scale,
                (y - self.translate_y) / self.scale,
                width / self.scale,
                height / self.scale,
            ]
        }
    }
}

/// Scene arrays written while runs are resolved.
struct ResolvedSprites<'a> {
    clips: &'a [ClipRect],
    monochrome: Vec<MonoSprite>,
    polychrome: &'a mut Vec<PolySprite>,
    damage_rectangles: &'a mut [DamageRect],
}

impl ResolvedSprites<'_> {
    fn push_glyph(&mut self, run: &VirtualTextRun, cached: &CachedGlyph, bounds: [f32; 4]) {
        let source = [
            cached.atlas_x as f32,
            cached.atlas_y as f32,
            cached.width as f32,
            cached.height as f32,
        ];
        if cached.is_color {
            self.polychrome.push(PolySprite {
                order: run.order,
                clip: run.clip,
                texture_id: cached.texture_id.0,
                layer: run.layer,
                bounds,
                source,
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, run.color[3]],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            });
        } else {
            self.monochrome.push(MonoSprite {
                order: run.order,
                clip: run.clip,
                texture_id: cached.texture_id.0,
                layer: run.layer,
                bounds,
                color: run.color,
                source,
            });
        }
    }

    /// Grows damage when the visible glyph box reaches outside the run's virtual sprite box.
    fn expand_damage_for_overhang(
        &mut self,
        run: &VirtualTextRun,
        transform: &RunTransform,
        clip: Option<&ClipRect>,
        resolved_bounding_box: [f32; 4],
    ) {
        if self.damage_rectangles.is_empty()
            || !(resolved_bounding_box[0] < resolved_bounding_box[2]
                && resolved_bounding_box[1] < resolved_bounding_box[3])
        {
            return;
        }
        let [mut minimum_x, mut minimum_y, mut maximum_x, mut maximum_y] = resolved_bounding_box;
        if let Some(clip) = clip
            && clip.bounds.iter().all(|value| value.is_finite())
        {
            minimum_x = minimum_x.max(clip.bounds[0]);
            minimum_y = minimum_y.max(clip.bounds[1]);
            maximum_x = maximum_x.min(clip.bounds[0] + clip.bounds[2]);
            maximum_y = maximum_y.min(clip.bounds[1] + clip.bounds[3]);
        }
        if !(minimum_x < maximum_x && minimum_y < maximum_y) {
            return;
        }

        let virtual_minimum_x = run.local_minimum_x * transform.scale + transform.translate_x;
        let virtual_minimum_y = run.local_minimum_y * transform.scale + transform.translate_y;
        let virtual_maximum_x = run.local_maximum_x * transform.scale + transform.translate_x;
        let virtual_maximum_y = run.local_maximum_y * transform.scale + transform.translate_y;

        let extends_outside = minimum_x < virtual_minimum_x
            || minimum_y < virtual_minimum_y
            || maximum_x > virtual_maximum_x
            || maximum_y > virtual_maximum_y;
        if extends_outside {
            expand_overlapping_damage(
                self.damage_rectangles,
                [
                    virtual_minimum_x,
                    virtual_minimum_y,
                    virtual_maximum_x,
                    virtual_maximum_y,
                ],
                [minimum_x, minimum_y, maximum_x, maximum_y],
            );
        }
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[inline]
fn decode_codepoint(raw: f32) -> char {
    clever_ffi::decode_codepoint(raw)
}

fn expand_overlapping_damage(
    damage_rectangles: &mut [DamageRect],
    virtual_bounding_box: [f32; 4],
    resolved_bounding_box: [f32; 4],
) {
    let _ = clever_ffi::expand_overlapping_damage(
        damage_rectangles,
        virtual_bounding_box,
        resolved_bounding_box,
    );
}
