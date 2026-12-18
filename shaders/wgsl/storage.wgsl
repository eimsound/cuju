// SPDX-License-Identifier: Apache-2.0
//
// SOURCE AND LICENSE NOTICE
//
// This file is derived from `shaders/wgsl/Fuju.storage.wgsl` of Fuju
// (https://github.com/eimsound/Fuju), whose NOTICE file reads "Fuju / Copyright 2026 Tryanks",
// and is licensed under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt` in this
// repository). Unlike most of Cuju, it is NOT under the MIT License: this file as a whole,
// including the changes made for Cuju, is distributed under Apache-2.0. See `NOTICE` and
// section 1.1 of `THIRD-PARTY-NOTICES.md`.
//
// MODIFIED: the Cuju contributors changed this file for Cuju. Which Fuju revision it was taken
// from is not recorded. Compared with `Fuju.storage.wgsl` at Fuju commit 98ecbcf, its comments
// are rewritten; its declarations and function bodies match apart from whitespace.

// Read-only storage buffer access layer appended to `cuju.wgsl` at build time.
// Bindings match the Vulkan descriptor set 0 layout per primitive kind.

@group(0) @binding(1) var<storage, read> quads: array<Quad>;
@group(0) @binding(2) var<storage, read> sprites: array<MonoSprite>;
@group(0) @binding(3) var<storage, read> clips: array<ClipRect>;
@group(0) @binding(4) var<storage, read> shadows: array<Shadow>;
@group(0) @binding(5) var<storage, read> underlines: array<Underline>;
@group(0) @binding(6) var<storage, read> poly_sprites: array<PolySprite>;
@group(0) @binding(7) var<storage, read> composites: array<LayerComposite>;
@group(0) @binding(10) var<storage, read> paths: array<PathFill>;

fn load_quad(index: u32) -> Quad {
    return quads[index];
}

fn load_sprite(index: u32) -> MonoSprite {
    return sprites[index];
}

fn load_clip(index: u32) -> ClipRect {
    return clips[index];
}

fn load_shadow(index: u32) -> Shadow {
    return shadows[index];
}

fn load_underline(index: u32) -> Underline {
    return underlines[index];
}

fn load_poly_sprite(index: u32) -> PolySprite {
    return poly_sprites[index];
}

fn load_composite(index: u32) -> LayerComposite {
    return composites[index];
}

fn load_path(index: u32) -> PathFill {
    return paths[index];
}
