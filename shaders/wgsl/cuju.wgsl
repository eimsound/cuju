// SPDX-License-Identifier: Apache-2.0
//
// SOURCE AND LICENSE NOTICE
//
// This file is derived from `shaders/wgsl/Fuju.wgsl` of Fuju
// (https://github.com/eimsound/Fuju), whose NOTICE file reads "Fuju / Copyright 2026 Tryanks",
// and is licensed under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt` in this
// repository). Unlike most of Cuju, it is NOT under the MIT License: this file as a whole,
// including the changes made for Cuju, is distributed under Apache-2.0. See `NOTICE` and
// section 1.1 of `THIRD-PARTY-NOTICES.md`.
//
// MODIFIED: the Cuju contributors changed this file for Cuju. Which Fuju revision it was taken
// from is not recorded. Compared with `Fuju.wgsl` at Fuju commit 98ecbcf, it has rewritten
// comments; it adds the helper function `quad_split_boxes`, the `quad_frame_vertex`,
// `quad_interior_vertex` and `simple_quad_*` entry points, and `SimpleQuadVaryings`; it has no
// path paint/blur pass (`PathPaintUniforms`, `path_paint_fragment`, `path_blur_*`,
// `path_region_contains`, `path_stop*`) and no video conversion pass (`yuv_fragment`,
// `chroma_texture`); and other code differs in places. This list describes differences observed against that one Fuju
// commit; it is not a complete change history.
//
// The shaders generated from this file (SPIR-V, HLSL source and bytecode, Metal source and
// libraries) do not keep these comments; `NOTICE` carries the attribution for them. The CPU
// reference renderer in `native/cuju-testing/clever/src/software_renderer/` contains Clever
// translations of functions of this file and carries its own notice.

// Unified WGSL shader source for Cuju's native Vulkan renderer.
//
// Combined with `storage.wgsl` at build time by `shell/cuju-vulkan/build.rs` and compiled
// via `naga` to SPIR-V (`$OUT_DIR/cuju.spv`).
//
// Coordinates are device pixels with the origin at the top-left of the target.
// Colors arrive as straight-alpha values in the sRGB transfer curve; fragment stages
// output premultiplied RGBA blended in gamma space with (ONE, ONE_MINUS_SRC_ALPHA)
// onto non-sRGB 8-bit targets (BGRA8_UNORM swapchain or RGBA8_UNORM offscreen).

// ---- Scene primitive layouts matching `cuju_platform::scene` byte-for-byte ----

struct ClipRect {
    bounds: vec4<f32>,          // offset 0:  x, y, width, height
    corner_radii: vec4<f32>,    // offset 16: top-left, top-right, bottom-right, bottom-left
    transform: vec3<f32>,       // offset 32: scale, offset_x, offset_y (target = scale * p + offset)
    clip_flags: u32,            // offset 44: reserved / clip flags
}

struct Quad {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    layer: u32,                 // offset 8
    reserved1: u32,             // offset 12
    bounds: vec4<f32>,          // offset 16: x, y, width, height
    background: vec4<f32>,      // offset 32: straight alpha
    border_color: vec4<f32>,    // offset 48: straight alpha
    corner_radii: vec4<f32>,    // offset 64: top-left, top-right, bottom-right, bottom-left
    border_widths: vec4<f32>,   // offset 80: left, top, right, bottom
}

struct Shadow {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    layer: u32,                 // offset 8
    inset: u32,                 // offset 12: non-zero = inset shadow
    bounds: vec4<f32>,          // offset 16: casting box bounds
    corner_radii: vec4<f32>,    // offset 32: casting box corner radii
    shape_bounds: vec4<f32>,    // offset 48: blurred shape bounds (offset + spread)
    shape_radii: vec4<f32>,     // offset 64: blurred shape corner radii
    color: vec4<f32>,           // offset 80: straight alpha
    sigma: f32,                 // offset 96: Gaussian standard deviation in device pixels
    reserved0: u32,             // offset 100
    reserved1: u32,             // offset 104
    reserved2: u32,             // offset 108
}

struct Underline {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    wavy: u32,                  // offset 8:  non-zero = sine wave underline
    layer: u32,                 // offset 12
    bounds: vec4<f32>,          // offset 16: x, y, width, height
    color: vec4<f32>,           // offset 32: straight alpha
    thickness: f32,             // offset 48
    amplitude: f32,             // offset 52
    wavelength: f32,            // offset 56
    reserved0: u32,             // offset 60
}

struct MonoSprite {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    texture_id: u32,            // offset 8
    layer: u32,                 // offset 12
    bounds: vec4<f32>,          // offset 16: x, y, width, height
    color: vec4<f32>,           // offset 32: straight alpha
    source: vec4<f32>,          // offset 48: x, y, width, height in texels
}

struct PolySprite {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    texture_id: u32,            // offset 8
    layer: u32,                 // offset 12
    bounds: vec4<f32>,          // offset 16: x, y, width, height
    source: vec4<f32>,          // offset 32: x, y, width, height in texels
    corner_radii: vec4<f32>,    // offset 48: top-left, top-right, bottom-right, bottom-left
    tint: vec4<f32>,            // offset 64: straight alpha tint
    nearest: u32,               // offset 80: non-zero = nearest-texel fetch
    reserved0: u32,             // offset 84
    reserved1: u32,             // offset 88
    reserved2: u32,             // offset 92
}

const LAYER_FLAG_SHAPE: u32 = 1u;
const LAYER_FLAG_BACKDROP: u32 = 2u;

struct LayerComposite {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    layer: u32,                 // offset 8
    source: u32,                // offset 12
    bounds: vec4<f32>,          // offset 16: drawn region / shape bounds
    corner_radii: vec4<f32>,    // offset 32: shape corner radii
    content_bounds: vec4<f32>,  // offset 48: content region bounds
    opacity: f32,               // offset 64
    backdrop_sigma: f32,        // offset 68
    flags: u32,                 // offset 72: LAYER_FLAG_SHAPE | LAYER_FLAG_BACKDROP
    reserved0: u32,             // offset 76
}

struct PathFill {
    order: u32,                 // offset 0
    clip: u32,                  // offset 4
    piece_count: u32,           // offset 8
    layer: u32,                 // offset 12
    bounds: vec4<f32>,          // offset 16
    color: vec4<f32>,           // offset 32: straight alpha
    is_color: u32,              // offset 48: 0 = R8 coverage texture, 1 = RGBA picture texture
    coverage_layer: u32,        // offset 52: array layer index
    coverage_offset: vec2<f32>, // offset 56: target pixel -> coverage texel offset
}

// ---- Per-pass uniform blocks ----

struct Uniforms {
    viewport: vec2<f32>,        // offset 0:  target dimensions in device pixels
    clip_count: u32,            // offset 8:  entries in the clip table
    reserved: u32,              // offset 12
    origin: vec2<f32>,          // offset 16: window position of target top-left pixel
    reserved1: vec2<f32>,       // offset 24
}

struct CompositeUniforms {
    content_rect: vec4<f32>,    // offset 0:  layer content texture rect in window pixels
    backdrop_rect: vec4<f32>,   // offset 16: xy = window pos of backdrop texel (0,0), z = scale
    backdrop_size: vec2<f32>,   // offset 32: backdrop texture dimensions in texels
    reserved: vec2<f32>,        // offset 40
}

const max_blur_taps: u32 = 32u;

struct BlurUniforms {
    source_offset: vec2<f32>,       // offset 0
    source_scale: vec2<f32>,        // offset 8
    inverse_source_size: vec2<f32>, // offset 16
    direction: vec2<f32>,           // offset 24
    tap_count: u32,                 // offset 32
    reserved0: u32,                 // offset 36
    reserved1: u32,                 // offset 40
    reserved2: u32,                 // offset 44
    taps: array<vec4<f32>, 32>,     // offset 48: x = offset in texels, y = weight
}

// ---- Uniform and texture bindings ----

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(8) var<uniform> layer: CompositeUniforms;
@group(0) @binding(9) var<uniform> blur: BlurUniforms;

@group(1) @binding(0) var bound_texture: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;
@group(1) @binding(3) var path_coverage: texture_2d_array<f32>;
@group(1) @binding(4) var path_pictures: texture_2d_array<f32>;

@group(2) @binding(0) var backdrop: texture_2d<f32>;

const antialias_threshold: f32 = 0.5;

// ---- Shared coordinate, transform, and SDF helpers ----

fn to_clip_space(position: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(
        (position - uniforms.origin) / uniforms.viewport * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0),
        0.0,
        1.0
    );
}

fn window_point(frag_position: vec4<f32>) -> vec2<f32> {
    return frag_position.xy + uniforms.origin;
}

fn unit_corner(vertex_id: u32) -> vec2<f32> {
    return vec2<f32>(f32(vertex_id & 1u), f32((vertex_id >> 1u) & 1u));
}

fn clamp_corner(vertex_id: u32, lo_in: vec2<f32>, hi_in: vec2<f32>, clip_bounds: vec4<f32>) -> vec2<f32> {
    let lo = max(lo_in, clip_bounds.xy);
    let hi = min(hi_in, clip_bounds.xy + clip_bounds.zw);
    if (any(hi <= lo)) {
        return lo;
    }
    return mix(lo, hi, unit_corner(vertex_id));
}

fn checked_clip(clip: u32) -> u32 {
    return select(0u, clip, clip < uniforms.clip_count);
}

fn is_identity(t: vec3<f32>) -> bool {
    return t.x == 1.0 && t.y == 0.0 && t.z == 0.0;
}

fn keeps_texels(t: vec3<f32>) -> bool {
    return t.x == 1.0 && all(floor(t.yz) == t.yz);
}

fn map_rect(r: vec4<f32>, t: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(r.xy * t.x + t.yz, r.zw * t.x);
}

fn transform_clip(clip_index: u32, clip: ClipRect) -> u32 {
    return select(clip_index + 1u, 0u, is_identity(clip.transform));
}

fn premultiply(color: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(color.rgb * color.a, color.a);
}

fn pick_corner_radius(center_to_point: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (center_to_point.x < 0.0) {
        return select(radii.w, radii.x, center_to_point.y < 0.0);
    }
    return select(radii.z, radii.y, center_to_point.y < 0.0);
}

fn rounded_rect_sdf_impl(corner_center_to_point: vec2<f32>, corner_radius: f32) -> f32 {
    if (corner_radius == 0.0) {
        return max(corner_center_to_point.x, corner_center_to_point.y);
    }
    let outside = length(max(vec2<f32>(0.0), corner_center_to_point));
    let inside = min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));
    return outside + inside - corner_radius;
}

fn rounded_rect_sdf(point: vec2<f32>, bounds: vec4<f32>, radii: vec4<f32>) -> f32 {
    let half_size = bounds.zw * 0.5;
    let center_to_point = point - (bounds.xy + half_size);
    let corner_radius = pick_corner_radius(center_to_point, radii);
    let corner_to_point = abs(center_to_point) - half_size;
    return rounded_rect_sdf_impl(corner_to_point + corner_radius, corner_radius);
}

fn clip_coverage(point: vec2<f32>, clip: ClipRect) -> f32 {
    return saturate(antialias_threshold - rounded_rect_sdf(point, clip.bounds, clip.corner_radii));
}

fn quarter_ellipse_sdf(point: vec2<f32>, radii: vec2<f32>) -> f32 {
    let circle_vector = point / radii;
    let unit_circle_sdf = length(circle_vector) - 1.0;
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

fn map_quad(q_in: Quad, t: vec3<f32>) -> Quad {
    var q = q_in;
    q.bounds = map_rect(q.bounds, t);
    q.corner_radii *= t.x;
    q.border_widths *= t.x;
    return q;
}

fn map_shadow(s_in: Shadow, t: vec3<f32>) -> Shadow {
    var s = s_in;
    s.bounds = map_rect(s.bounds, t);
    s.corner_radii *= t.x;
    s.shape_bounds = map_rect(s.shape_bounds, t);
    s.shape_radii *= t.x;
    s.sigma *= t.x;
    return s;
}

fn map_underline(u_in: Underline, t: vec3<f32>) -> Underline {
    var u = u_in;
    u.bounds = map_rect(u.bounds, t);
    u.thickness *= t.x;
    u.amplitude *= t.x;
    u.wavelength *= t.x;
    return u;
}

fn map_poly_sprite(p_in: PolySprite, t: vec3<f32>) -> PolySprite {
    var p = p_in;
    p.bounds = map_rect(p.bounds, t);
    p.corner_radii *= t.x;
    return p;
}

// ---- Quads ----

struct QuadVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) quad: u32,
    @location(1) @interpolate(flat, either) rounded_clip: u32,
    @location(2) @interpolate(flat, either) simple: u32,
    @location(3) @interpolate(flat, either) transform_clip: u32,
}

@vertex
fn quad_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> QuadVaryings {
    var quad = load_quad(instance_id);
    let clip_index = checked_clip(quad.clip);
    let clip = load_clip(clip_index);
    quad = map_quad(quad, clip.transform);

    var lo = quad.bounds.xy;
    var hi = quad.bounds.xy + quad.bounds.zw;
    let shaped = any(quad.corner_radii != vec4<f32>(0.0)) || any(quad.border_widths != vec4<f32>(0.0));
    let aligned = all(floor(vec4<f32>(lo, hi)) == vec4<f32>(lo, hi));
    let rounded_clip = any(clip.corner_radii != vec4<f32>(0.0));

    if (shaped || !aligned) {
        lo -= vec2<f32>(1.0);
        hi += vec2<f32>(1.0);
    }

    var output: QuadVaryings;
    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.quad = instance_id;
    output.rounded_clip = select(0u, clip_index, rounded_clip);
    output.simple = select(0u, 1u, !shaped && aligned && !rounded_clip);
    output.transform_clip = transform_clip(clip_index, clip);
    return output;
}

fn shade_quad(point: vec2<f32>, quad: Quad) -> vec4<f32> {
    let background = premultiply(quad.background);

    let half_size = quad.bounds.zw * 0.5;
    let center_to_point = point - (quad.bounds.xy + half_size);
    let corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);

    let border = vec2<f32>(
        select(quad.border_widths.z, quad.border_widths.x, center_to_point.x < 0.0),
        select(quad.border_widths.w, quad.border_widths.y, center_to_point.y < 0.0)
    );

    let reduced_border = vec2<f32>(
        select(border.x, -antialias_threshold, border.x == 0.0),
        select(border.y, -antialias_threshold, border.y == 0.0)
    );

    let corner_to_point = abs(center_to_point) - half_size;
    let corner_center_to_point = corner_to_point + corner_radius;
    let is_near_rounded_corner = corner_center_to_point.x >= 0.0 && corner_center_to_point.y >= 0.0;

    let straight_border_inner_corner_to_point = corner_to_point + reduced_border;
    let is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 || straight_border_inner_corner_to_point.y > 0.0;
    let is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold;

    if (is_within_inner_straight_border && !is_near_rounded_corner) {
        return background;
    }

    let outer_sdf = rounded_rect_sdf_impl(corner_center_to_point, corner_radius);

    var inner_sdf: f32;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
        inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
    } else if (is_beyond_inner_straight_border) {
        inner_sdf = -1.0;
    } else if (reduced_border.x == reduced_border.y) {
        inner_sdf = -(outer_sdf + reduced_border.x);
    } else {
        let ellipse_radii = max(vec2<f32>(0.0), vec2<f32>(corner_radius) - reduced_border);
        if (ellipse_radii.x <= 0.0 || ellipse_radii.y <= 0.0) {
            inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
        } else {
            inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
        }
    }

    var color = background;
    let border_sdf = max(inner_sdf, outer_sdf);
    if (border_sdf < antialias_threshold) {
        let border_color = premultiply(quad.border_color);
        let border_over_background = border_color + background * (1.0 - border_color.a);
        color = mix(background, border_over_background, saturate(antialias_threshold - inner_sdf));
    }

    return color * saturate(antialias_threshold - outer_sdf);
}

@fragment
fn quad_fragment(input: QuadVaryings) -> @location(0) vec4<f32> {
    var quad = load_quad(input.quad);
    if (input.simple != 0u) {
        return premultiply(quad.background);
    }
    if (input.transform_clip != 0u) {
        quad = map_quad(quad, load_clip(input.transform_clip - 1u).transform);
    }

    let point = window_point(input.position);
    var color = shade_quad(point, quad);
    if (input.rounded_clip != 0u) {
        color *= clip_coverage(point, load_clip(input.rounded_clip));
    }
    return color;
}

struct SimpleQuadVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) color: vec4<f32>,
}

fn quad_split_boxes(quad: Quad, clip_bounds: vec4<f32>) -> array<vec4<f32>, 2> {
    let lo = quad.bounds.xy;
    let hi = quad.bounds.xy + quad.bounds.zw;
    let clip_lo = clip_bounds.xy;
    let clip_hi = clip_bounds.xy + clip_bounds.zw;
    let olo = clamp(lo - vec2<f32>(1.0), clip_lo, clip_hi);
    let ohi = clamp(hi + vec2<f32>(1.0), clip_lo, clip_hi);

    let inset_l = max(0.0, max(max(quad.corner_radii.x, quad.corner_radii.w), quad.border_widths.x)) + 1.0;
    let inset_t = max(0.0, max(max(quad.corner_radii.x, quad.corner_radii.y), quad.border_widths.y)) + 1.0;
    let inset_r = max(0.0, max(max(quad.corner_radii.y, quad.corner_radii.z), quad.border_widths.z)) + 1.0;
    let inset_b = max(0.0, max(max(quad.corner_radii.w, quad.corner_radii.z), quad.border_widths.w)) + 1.0;

    let ilo = clamp(ceil(max(lo + vec2<f32>(inset_l, inset_t), clip_lo)), olo, ohi);
    let ihi = clamp(floor(min(hi - vec2<f32>(inset_r, inset_b), clip_hi)), ilo, ohi);
    return array<vec4<f32>, 2>(vec4<f32>(olo, ohi), vec4<f32>(ilo, ihi));
}

@vertex
fn simple_quad_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> SimpleQuadVaryings {
    var quad = load_quad(instance_id);
    let clip_index = checked_clip(quad.clip);
    let clip = load_clip(clip_index);
    quad.bounds = map_rect(quad.bounds, clip.transform);

    let lo = quad.bounds.xy;
    let hi = quad.bounds.xy + quad.bounds.zw;
    var output: SimpleQuadVaryings;
    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.color = premultiply(quad.background);
    return output;
}

@vertex
fn quad_interior_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> SimpleQuadVaryings {
    var quad = load_quad(instance_id);
    let clip_index = checked_clip(quad.clip);
    let clip = load_clip(clip_index);
    quad = map_quad(quad, clip.transform);

    let boxes = quad_split_boxes(quad, clip.bounds);
    let ibox = boxes[1];
    let p = mix(ibox.xy, ibox.zw, unit_corner(vertex_id));
    var output: SimpleQuadVaryings;
    output.position = to_clip_space(p);
    output.color = premultiply(quad.background);
    return output;
}

@vertex
fn quad_frame_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> QuadVaryings {
    var quad = load_quad(instance_id);
    let clip_index = checked_clip(quad.clip);
    let clip = load_clip(clip_index);
    quad = map_quad(quad, clip.transform);

    let boxes = quad_split_boxes(quad, clip.bounds);
    let obox = boxes[0];
    let ibox = boxes[1];
    let ring = vertex_id >> 1u;
    let is_inner = (vertex_id & 1u) != 0u;
    let box_rect = select(obox, ibox, is_inner);
    var p: vec2<f32>;
    switch ring {
        case 0u: { p = vec2<f32>(box_rect.x, box_rect.y); }
        case 1u: { p = vec2<f32>(box_rect.z, box_rect.y); }
        case 2u: { p = vec2<f32>(box_rect.z, box_rect.w); }
        case 3u: { p = vec2<f32>(box_rect.x, box_rect.w); }
        default: { p = vec2<f32>(box_rect.x, box_rect.y); }
    }

    var output: QuadVaryings;
    output.position = to_clip_space(p);
    output.quad = instance_id;
    output.rounded_clip = 0u;
    output.simple = 0u;
    output.transform_clip = transform_clip(clip_index, clip);
    return output;
}

@fragment
fn simple_quad_fragment(input: SimpleQuadVaryings) -> @location(0) vec4<f32> {
    return input.color;
}

// ---- Monochrome sprites (Alpha8 glyph masks) ----

struct SpriteVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat, either) sprite: u32,
    @location(2) @interpolate(flat, either) rounded_clip: u32,
    @location(3) @interpolate(flat, either) filtered: u32,
}

@vertex
fn mono_sprite_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> SpriteVaryings {
    var sprite = load_sprite(instance_id);
    let clip_index = checked_clip(sprite.clip);
    let clip = load_clip(clip_index);
    sprite.bounds = map_rect(sprite.bounds, clip.transform);

    let lo = sprite.bounds.xy;
    let hi = sprite.bounds.xy + sprite.bounds.zw;
    let position = clamp_corner(vertex_id, lo, hi, clip.bounds);

    let exact_texels = keeps_texels(clip.transform)
        && all(floor(sprite.bounds.xy) == sprite.bounds.xy)
        && all(sprite.bounds.zw == sprite.source.zw);

    var output: SpriteVaryings;
    output.position = to_clip_space(position);
    output.texel = sprite.source.xy + (position - lo) * (sprite.source.zw / sprite.bounds.zw);
    output.sprite = instance_id;
    output.rounded_clip = select(0u, clip_index, any(clip.corner_radii != vec4<f32>(0.0)));
    output.filtered = select(1u, 0u, exact_texels);
    return output;
}

fn sample_mask(mask: texture_2d<f32>, texel: vec2<f32>, source: vec4<f32>) -> f32 {
    let lo = source.xy + 0.5;
    let hi = max(lo, source.xy + source.zw - 0.5);
    let f = clamp(texel, lo, hi) - 0.5;
    let base = floor(f);
    let t = f - base;
    let limit = textureDimensions(mask) - vec2<u32>(1u);
    let p0 = min(vec2<u32>(max(base, vec2<f32>(0.0))), limit);
    let p1 = min(p0 + vec2<u32>(1u), limit);
    let top = mix(textureLoad(mask, vec2<u32>(p0.x, p0.y), 0).r, textureLoad(mask, vec2<u32>(p1.x, p0.y), 0).r, t.x);
    let bottom = mix(textureLoad(mask, vec2<u32>(p0.x, p1.y), 0).r, textureLoad(mask, vec2<u32>(p1.x, p1.y), 0).r, t.x);
    return mix(top, bottom, t.y);
}

@fragment
fn mono_sprite_fragment(input: SpriteVaryings) -> @location(0) vec4<f32> {
    let sprite = load_sprite(input.sprite);
    var coverage: f32;
    if (input.filtered != 0u) {
        coverage = sample_mask(bound_texture, input.texel, sprite.source);
    } else {
        let first = sprite.source.xy;
        let last = max(first, sprite.source.xy + sprite.source.zw - 1.0);
        let max_coord = vec2<i32>(textureDimensions(bound_texture)) - vec2<i32>(1);
        let clamped = clamp(clamp(floor(input.texel), first, last), vec2<f32>(0.0), vec2<f32>(max_coord));
        let coord = clamp(vec2<i32>(clamped), vec2<i32>(0), max_coord);
        coverage = textureLoad(bound_texture, coord, 0).r;
    }

    var alpha = sprite.color.a * coverage;
    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(window_point(input.position), load_clip(input.rounded_clip));
    }
    return vec4<f32>(sprite.color.rgb * alpha, alpha);
}

// ---- Vector paths (4x MSAA stencil-then-cover + main pass) ----

@vertex
fn path_coverage_vertex(@location(0) position: vec2<f32>) -> @builtin(position) vec4<f32> {
    return to_clip_space(position);
}

@fragment
fn path_stencil_fragment() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

@vertex
fn path_cover_vertex(@builtin(vertex_index) vertex_id: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(unit_corner(vertex_id) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn path_cover_fragment() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}

struct PathVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat, either) path: u32,
    @location(2) @interpolate(flat, either) rounded_clip: u32,
}

@vertex
fn path_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> PathVaryings {
    let path = load_path(instance_id);
    let clip_index = checked_clip(path.clip);
    let clip = load_clip(clip_index);
    let bounds = map_rect(path.bounds, clip.transform);

    let lo = floor(bounds.xy);
    let hi = ceil(bounds.xy + bounds.zw);
    let position = clamp_corner(vertex_id, lo, hi, clip.bounds);

    var output: PathVaryings;
    output.position = to_clip_space(position);
    output.texel = position + path.coverage_offset;
    output.path = instance_id;
    output.rounded_clip = select(0u, clip_index, any(clip.corner_radii != vec4<f32>(0.0)));
    return output;
}

@fragment
fn path_fragment(input: PathVaryings) -> @location(0) vec4<f32> {
    let path = load_path(input.path);
    var alpha = path.color.a;
    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(window_point(input.position), load_clip(input.rounded_clip));
    }
    if (path.is_color != 0u) {
        let last = vec2<f32>(textureDimensions(path_pictures) - vec2<u32>(1u));
        let picture_layer = min(path.coverage_layer, textureNumLayers(path_pictures) - 1u);
        let texel = vec2<i32>(clamp(floor(input.texel), vec2<f32>(0.0), last));
        return textureLoad(path_pictures, texel, i32(picture_layer), 0) * alpha;
    }

    let last = vec2<f32>(textureDimensions(path_coverage) - vec2<u32>(1u));
    let coverage_layer = min(path.coverage_layer, textureNumLayers(path_coverage) - 1u);
    let texel = vec2<i32>(clamp(floor(input.texel), vec2<f32>(0.0), last));
    alpha *= textureLoad(path_coverage, texel, i32(coverage_layer), 0).r;
    return vec4<f32>(path.color.rgb * alpha, alpha);
}

// ---- Shadows (analytical Gaussian box shadows, outer & inset) ----

fn erf_approx(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    let y = 1.0 - poly * exp(-a * a);
    return select(y, -y, x < 0.0);
}

fn row_coverage(x0: f32, x1: f32, px: f32, k: f32) -> f32 {
    if (x1 <= x0) {
        return 0.0;
    }
    return 0.5 * (erf_approx((x1 - px) * k) - erf_approx((x0 - px) * k));
}

fn band_coverage(
    p: vec2<f32>,
    band_lo: f32,
    band_hi: f32,
    centre_y: f32,
    r: f32,
    x0: f32,
    x1: f32,
    sigma: f32,
    k: f32
) -> f32 {
    let lo = max(band_lo, p.y - 3.0 * sigma);
    let hi = min(band_hi, p.y + 3.0 * sigma);
    if (hi <= lo || r <= 0.0) {
        return 0.0;
    }

    let side = select(1.0, -1.0, band_lo < centre_y);
    let angle_lo = acos(min(1.0, abs(lo - centre_y) / r));
    let angle_hi = acos(min(1.0, abs(hi - centre_y) / r));
    let step_angle = (angle_hi - angle_lo) / 6.0;
    var previous_y = lo;
    var previous = erf_approx((lo - p.y) * k);
    var total = 0.0;
    for (var i = 1; i <= 6; i++) {
        let y = select(centre_y + side * r * cos(angle_lo + step_angle * f32(i)), hi, i == 6);
        let next = erf_approx((y - p.y) * k);
        let dy = abs(0.5 * (previous_y + y) - centre_y);
        let inset = r - sqrt(max(0.0, r * r - dy * dy));
        total += 0.5 * abs(next - previous) * row_coverage(x0 + inset, x1 - inset, p.x, k);
        previous = next;
        previous_y = y;
    }
    return total;
}

fn blurred_rounded_rect(p: vec2<f32>, rect: vec4<f32>, radii: vec4<f32>, sigma: f32) -> f32 {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.z;
    let y1 = rect.y + rect.w;
    if (rect.z <= 0.0 || rect.w <= 0.0) {
        return 0.0;
    }

    let k = 1.0 / (sigma * 1.41421356);
    let left = p.x < x0 + rect.z * 0.5;
    let limit = 0.5 * min(rect.z, rect.w);
    let r_top = min(select(radii.y, radii.x, left), limit);
    let r_bottom = min(select(radii.z, radii.w, left), limit);

    let middle = row_coverage(x0, x1, p.x, k) *
        0.5 * (erf_approx((y1 - r_bottom - p.y) * k) - erf_approx((y0 + r_top - p.y) * k));
    let top = band_coverage(p, y0, y0 + r_top, y0 + r_top, r_top, x0, x1, sigma, k);
    let bottom = band_coverage(p, y1 - r_bottom, y1, y1 - r_bottom, r_bottom, x0, x1, sigma, k);
    return saturate(middle + top + bottom);
}

struct ShadowVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) shadow: u32,
    @location(1) @interpolate(flat, either) rounded_clip: u32,
    @location(2) @interpolate(flat, either) transform_clip: u32,
}

@vertex
fn shadow_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> ShadowVaryings {
    var shadow = load_shadow(instance_id);
    let clip_index = checked_clip(shadow.clip);
    let clip = load_clip(clip_index);
    shadow = map_shadow(shadow, clip.transform);

    var lo: vec2<f32>;
    var hi: vec2<f32>;
    if (shadow.inset != 0u) {
        lo = shadow.bounds.xy - 1.0;
        hi = shadow.bounds.xy + shadow.bounds.zw + 1.0;
    } else {
        let margin = 3.0 * shadow.sigma + 1.0;
        lo = shadow.shape_bounds.xy - margin;
        hi = shadow.shape_bounds.xy + shadow.shape_bounds.zw + margin;
    }

    var output: ShadowVaryings;
    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.shadow = instance_id;
    output.rounded_clip = select(0u, clip_index, any(clip.corner_radii != vec4<f32>(0.0)));
    output.transform_clip = transform_clip(clip_index, clip);
    return output;
}

@fragment
fn shadow_fragment(input: ShadowVaryings) -> @location(0) vec4<f32> {
    var shadow = load_shadow(input.shadow);
    if (input.transform_clip != 0u) {
        shadow = map_shadow(shadow, load_clip(input.transform_clip - 1u).transform);
    }
    let point = window_point(input.position);

    let box_cov = saturate(antialias_threshold - rounded_rect_sdf(point, shadow.bounds, shadow.corner_radii));
    var shape = 0.0;
    if (shadow.sigma > 0.0) {
        shape = blurred_rounded_rect(point, shadow.shape_bounds, shadow.shape_radii, shadow.sigma);
    } else if (shadow.shape_bounds.z > 0.0 && shadow.shape_bounds.w > 0.0) {
        shape = saturate(antialias_threshold - rounded_rect_sdf(point, shadow.shape_bounds, shadow.shape_radii));
    }

    var alpha = select(shape * (1.0 - box_cov), (1.0 - shape) * box_cov, shadow.inset != 0u);
    alpha *= shadow.color.a;
    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(point, load_clip(input.rounded_clip));
    }
    return vec4<f32>(shadow.color.rgb * alpha, alpha);
}

// ---- Underlines (straight and wavy) ----

struct UnderlineVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) underline: u32,
    @location(1) @interpolate(flat, either) rounded_clip: u32,
    @location(2) @interpolate(flat, either) transform_clip: u32,
}

@vertex
fn underline_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> UnderlineVaryings {
    var underline = load_underline(instance_id);
    let clip_index = checked_clip(underline.clip);
    let clip = load_clip(clip_index);
    underline = map_underline(underline, clip.transform);

    let lo = underline.bounds.xy;
    let hi = underline.bounds.xy + underline.bounds.zw;

    var output: UnderlineVaryings;
    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.underline = instance_id;
    output.rounded_clip = select(0u, clip_index, any(clip.corner_radii != vec4<f32>(0.0)));
    output.transform_clip = transform_clip(clip_index, clip);
    return output;
}

@fragment
fn underline_fragment(input: UnderlineVaryings) -> @location(0) vec4<f32> {
    var underline = load_underline(input.underline);
    if (input.transform_clip != 0u) {
        underline = map_underline(underline, load_clip(input.transform_clip - 1u).transform);
    }
    let point = window_point(input.position);
    var alpha = underline.color.a;
    if (underline.wavy != 0u) {
        let frequency = 6.28318531 / max(underline.wavelength, 1e-4);
        let phase = (point.x - underline.bounds.x) * frequency;
        let centre = underline.bounds.y + underline.bounds.w * 0.5;
        let curve = centre + underline.amplitude * sin(phase);
        let slope = underline.amplitude * frequency * cos(phase);
        let distance = abs(point.y - curve) / sqrt(1.0 + slope * slope);
        alpha *= saturate(underline.thickness * 0.5 + antialias_threshold - distance);
    }

    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(point, load_clip(input.rounded_clip));
    }
    return vec4<f32>(underline.color.rgb * alpha, alpha);
}

// ---- Colour sprites (premultiplied RGBA8 textures) ----

struct PolySpriteVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat, either) sprite: u32,
    @location(2) @interpolate(flat, either) rounded_clip: u32,
    @location(3) @interpolate(flat, either) transform_clip: u32,
}

@vertex
fn poly_sprite_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> PolySpriteVaryings {
    var sprite = load_poly_sprite(instance_id);
    let clip_index = checked_clip(sprite.clip);
    let clip = load_clip(clip_index);
    sprite = map_poly_sprite(sprite, clip.transform);

    let lo = sprite.bounds.xy;
    let hi = sprite.bounds.xy + sprite.bounds.zw;
    let position = clamp_corner(vertex_id, lo, hi, clip.bounds);

    var output: PolySpriteVaryings;
    output.position = to_clip_space(position);
    output.texel = sprite.source.xy + (position - lo) * (sprite.source.zw / sprite.bounds.zw);
    output.sprite = instance_id;
    output.rounded_clip = select(0u, clip_index, any(clip.corner_radii != vec4<f32>(0.0)));
    output.transform_clip = transform_clip(clip_index, clip);
    return output;
}

@fragment
fn poly_sprite_fragment(input: PolySpriteVaryings) -> @location(0) vec4<f32> {
    var sprite = load_poly_sprite(input.sprite);
    if (input.transform_clip != 0u) {
        sprite = map_poly_sprite(sprite, load_clip(input.transform_clip - 1u).transform);
    }
    let size = vec2<f32>(textureDimensions(bound_texture));
    let lo = sprite.source.xy + 0.5;
    let hi = max(lo, sprite.source.xy + sprite.source.zw - 0.5);
    var texel = textureSample(bound_texture, linear_sampler, clamp(input.texel, lo, hi) / size);
    if (sprite.nearest != 0u) {
        let first = sprite.source.xy;
        let last = max(first, sprite.source.xy + sprite.source.zw - 1.0);
        let max_coord = vec2<i32>(textureDimensions(bound_texture)) - vec2<i32>(1);
        let clamped = clamp(clamp(floor(input.texel), first, last), vec2<f32>(0.0), vec2<f32>(max_coord));
        let coord = clamp(vec2<i32>(clamped), vec2<i32>(0), max_coord);
        texel = textureLoad(bound_texture, coord, 0);
    }

    let point = window_point(input.position);
    var coverage = sprite.tint.a;
    if (any(sprite.corner_radii != vec4<f32>(0.0))) {
        coverage *= saturate(antialias_threshold - rounded_rect_sdf(point, sprite.bounds, sprite.corner_radii));
    }
    if (input.rounded_clip != 0u) {
        coverage *= clip_coverage(point, load_clip(input.rounded_clip));
    }
    return vec4<f32>(texel.rgb * sprite.tint.rgb, texel.a) * coverage;
}

// ---- Layer composites ----

struct CompositeVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) composite: u32,
    @location(1) @interpolate(flat, either) rounded_clip: u32,
}

@vertex
fn composite_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> CompositeVaryings {
    let composite = load_composite(instance_id);
    let clip_index = checked_clip(composite.clip);
    let clip = load_clip(clip_index);

    var lo = composite.bounds.xy;
    var hi = composite.bounds.xy + composite.bounds.zw;
    if ((composite.flags & LAYER_FLAG_SHAPE) != 0u) {
        lo -= vec2<f32>(1.0);
        hi += vec2<f32>(1.0);
    }

    var output: CompositeVaryings;
    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.composite = instance_id;
    output.rounded_clip = select(0u, clip_index, any(clip.corner_radii != vec4<f32>(0.0)));
    return output;
}

@fragment
fn composite_fragment(input: CompositeVaryings) -> @location(0) vec4<f32> {
    let composite = load_composite(input.composite);
    let point = window_point(input.position);

    var color = vec4<f32>(0.0);
    let local = point - layer.content_rect.xy;
    let tex_dims = textureDimensions(bound_texture);
    if (all(local >= vec2<f32>(0.0)) && all(local < layer.content_rect.zw) && all(local < vec2<f32>(tex_dims))) {
        let max_coord = vec2<i32>(tex_dims) - vec2<i32>(1);
        let coord = clamp(vec2<i32>(local), vec2<i32>(0), max_coord);
        color = textureLoad(bound_texture, coord, 0);
    }

    if ((composite.flags & LAYER_FLAG_BACKDROP) != 0u) {
        let texel = (point - layer.backdrop_rect.xy) / layer.backdrop_rect.z;
        let blurred = textureSampleLevel(backdrop, linear_sampler, texel / layer.backdrop_size, 0.0);
        color += blurred * (1.0 - color.a);
    }

    var coverage = composite.opacity;
    if ((composite.flags & LAYER_FLAG_SHAPE) != 0u) {
        coverage *= saturate(antialias_threshold - rounded_rect_sdf(point, composite.bounds, composite.corner_radii));
    }
    if (input.rounded_clip != 0u) {
        coverage *= clip_coverage(point, load_clip(input.rounded_clip));
    }
    return color * coverage;
}

// ---- Fullscreen blur, downsample, and solid fill passes ----

struct FullscreenVaryings {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn fullscreen_vertex(@builtin(vertex_index) vertex_id: u32) -> FullscreenVaryings {
    let corner = unit_corner(vertex_id);
    var output: FullscreenVaryings;
    output.position = vec4<f32>(corner * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    return output;
}

@fragment
fn blur_fragment(input: FullscreenVaryings) -> @location(0) vec4<f32> {
    let centre = input.position.xy * blur.source_scale + blur.source_offset;
    var sum = textureSampleLevel(bound_texture, linear_sampler, centre * blur.inverse_source_size, 0.0) * blur.taps[0].y;
    for (var i = 1u; i < min(blur.tap_count, max_blur_taps); i++) {
        let offset = blur.direction * blur.taps[i].x;
        sum += (textureSampleLevel(bound_texture, linear_sampler, (centre + offset) * blur.inverse_source_size, 0.0) +
                textureSampleLevel(bound_texture, linear_sampler, (centre - offset) * blur.inverse_source_size, 0.0)) * blur.taps[i].y;
    }
    return sum;
}

@fragment
fn fill_fragment(input: FullscreenVaryings) -> @location(0) vec4<f32> {
    return blur.taps[0];
}

@fragment
fn downsample_fragment(input: FullscreenVaryings) -> @location(0) vec4<f32> {
    let centre = input.position.xy * blur.source_scale + blur.source_offset;
    let taps = max(blur.tap_count, 1u);
    if (taps == 1u && blur.source_scale.x == 1.0) {
        return textureSampleLevel(bound_texture, linear_sampler, centre * blur.inverse_source_size, 0.0);
    }

    var sum = vec4<f32>(0.0);
    let first = 1.0 - f32(taps);
    for (var j = 0u; j < taps; j++) {
        for (var i = 0u; i < taps; i++) {
            let offset = vec2<f32>(first + 2.0 * f32(i), first + 2.0 * f32(j));
            sum += textureSampleLevel(bound_texture, linear_sampler, (centre + offset) * blur.inverse_source_size, 0.0);
        }
    }
    return sum / f32(taps * taps);
}
