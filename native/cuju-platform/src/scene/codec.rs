//! `SceneData` container and its binary stream codec.

use bytemuck::{Pod, Zeroable};

use super::primitives::{
    ClipRect, DamageRect, LayerComposite, MonoSprite, PathFill, PathVertex, PolySprite, Quad,
    Shadow, Underline,
};
use super::records::{
    SceneCursor, decode_clip, decode_damage_rect, decode_layer, decode_mono_sprite,
    decode_path_fill, decode_path_vertex, decode_poly_sprite, decode_quad, decode_shadow,
    decode_underline, encode_clip, encode_damage_rect, encode_layer, encode_mono_sprite,
    encode_path_fill, encode_path_vertex, encode_poly_sprite, encode_quad, encode_shadow,
    encode_underline, push_u32,
};
use crate::protocol::CodecError;

/// Magic header for GPU scene byte streams (`"CUJU"` in little-endian).
pub const SCENE_MAGIC: u32 = 0x554A_5543;

/// Version number for the GPU scene binary stream layout.
pub const SCENE_VERSION: u32 = 1;

/// 64-byte little-endian header at the start of `outSceneBytes`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SceneHeader {
    pub magic: u32,
    pub version: u32,
    pub clip_count: u32,
    pub quad_count: u32,
    pub shadow_count: u32,
    pub underline_count: u32,
    pub mono_sprite_count: u32,
    pub poly_sprite_count: u32,
    pub layer_count: u32,
    pub path_fill_count: u32,
    pub path_vertex_count: u32,
    pub damage_rect_count: u32,
    pub reserved: [u32; 4],
}

/// Decoded GPU scene payload holding all primitive arrays in wire order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneData {
    pub clips: Vec<ClipRect>,
    pub quads: Vec<Quad>,
    pub shadows: Vec<Shadow>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonoSprite>,
    pub polychrome_sprites: Vec<PolySprite>,
    pub layers: Vec<LayerComposite>,
    pub path_fills: Vec<PathFill>,
    pub path_vertices: Vec<PathVertex>,
    pub damage_rectangles: Vec<DamageRect>,
}

/// Encodes `scene` into a newly allocated little-endian byte stream.
pub fn encode_scene(scene: &SceneData) -> Vec<u8> {
    let mut output = Vec::new();
    encode_scene_into(scene, &mut output);
    output
}

/// Encodes `scene` into `output`, clearing any previous contents and reusing capacity.
pub fn encode_scene_into(scene: &SceneData, output: &mut Vec<u8>) {
    output.clear();
    let total_bytes = 64usize
        + scene.clips.len() * size_of::<ClipRect>()
        + scene.quads.len() * size_of::<Quad>()
        + scene.shadows.len() * size_of::<Shadow>()
        + scene.underlines.len() * size_of::<Underline>()
        + scene.monochrome_sprites.len() * size_of::<MonoSprite>()
        + scene.polychrome_sprites.len() * size_of::<PolySprite>()
        + scene.layers.len() * size_of::<LayerComposite>()
        + scene.path_fills.len() * size_of::<PathFill>()
        + scene.path_vertices.len() * size_of::<PathVertex>()
        + scene.damage_rectangles.len() * size_of::<DamageRect>();
    output.reserve(total_bytes);

    encode_scene_header(scene, output);
    for item in &scene.clips {
        encode_clip(output, item);
    }
    for item in &scene.quads {
        encode_quad(output, item);
    }
    for item in &scene.shadows {
        encode_shadow(output, item);
    }
    for item in &scene.underlines {
        encode_underline(output, item);
    }
    for item in &scene.monochrome_sprites {
        encode_mono_sprite(output, item);
    }
    for item in &scene.polychrome_sprites {
        encode_poly_sprite(output, item);
    }
    for item in &scene.layers {
        encode_layer(output, item);
    }
    for item in &scene.path_fills {
        encode_path_fill(output, item);
    }
    for item in &scene.path_vertices {
        encode_path_vertex(output, item);
    }
    for item in &scene.damage_rectangles {
        encode_damage_rect(output, item);
    }
}

fn encode_scene_header(scene: &SceneData, output: &mut Vec<u8>) {
    let count_u32 = |length: usize| -> u32 {
        u32::try_from(length).expect("scene primitive count exceeds u32::MAX")
    };

    push_u32(output, SCENE_MAGIC);
    push_u32(output, SCENE_VERSION);
    push_u32(output, count_u32(scene.clips.len()));
    push_u32(output, count_u32(scene.quads.len()));
    push_u32(output, count_u32(scene.shadows.len()));
    push_u32(output, count_u32(scene.underlines.len()));
    push_u32(output, count_u32(scene.monochrome_sprites.len()));
    push_u32(output, count_u32(scene.polychrome_sprites.len()));
    push_u32(output, count_u32(scene.layers.len()));
    push_u32(output, count_u32(scene.path_fills.len()));
    push_u32(output, count_u32(scene.path_vertices.len()));
    push_u32(output, count_u32(scene.damage_rectangles.len()));
    for _ in 0..4 {
        push_u32(output, 0);
    }
}

/// Decodes a little-endian GPU scene byte stream, validating header magic, version, and total length.
pub fn decode_scene(bytes: &[u8]) -> Result<SceneData, CodecError> {
    if bytes.len() < size_of::<SceneHeader>() {
        return Err(CodecError::UnexpectedEof {
            needed: size_of::<SceneHeader>(),
            remaining: bytes.len(),
        });
    }

    let mut cursor = SceneCursor::new(bytes);
    let header = decode_scene_header(&mut cursor)?;
    let total_bytes = checked_scene_size(&[
        (header.clip_count as usize, size_of::<ClipRect>()),
        (header.quad_count as usize, size_of::<Quad>()),
        (header.shadow_count as usize, size_of::<Shadow>()),
        (header.underline_count as usize, size_of::<Underline>()),
        (header.mono_sprite_count as usize, size_of::<MonoSprite>()),
        (header.poly_sprite_count as usize, size_of::<PolySprite>()),
        (header.layer_count as usize, size_of::<LayerComposite>()),
        (header.path_fill_count as usize, size_of::<PathFill>()),
        (header.path_vertex_count as usize, size_of::<PathVertex>()),
        (header.damage_rect_count as usize, size_of::<DamageRect>()),
    ])?;

    if bytes.len() < total_bytes {
        return Err(CodecError::UnexpectedEof {
            needed: total_bytes,
            remaining: bytes.len(),
        });
    }
    if bytes.len() > total_bytes {
        return Err(CodecError::TrailingBytes {
            count: bytes.len() - total_bytes,
        });
    }

    let clips = read_items(header.clip_count as usize, &mut cursor, decode_clip)?;
    let quads = read_items(header.quad_count as usize, &mut cursor, decode_quad)?;
    let shadows = read_items(header.shadow_count as usize, &mut cursor, decode_shadow)?;
    let underlines = read_items(
        header.underline_count as usize,
        &mut cursor,
        decode_underline,
    )?;
    let monochrome_sprites = read_items(
        header.mono_sprite_count as usize,
        &mut cursor,
        decode_mono_sprite,
    )?;
    let polychrome_sprites = read_items(
        header.poly_sprite_count as usize,
        &mut cursor,
        decode_poly_sprite,
    )?;
    let layers = read_items(header.layer_count as usize, &mut cursor, decode_layer)?;
    let path_fills = read_items(
        header.path_fill_count as usize,
        &mut cursor,
        decode_path_fill,
    )?;
    let path_vertices = read_items(
        header.path_vertex_count as usize,
        &mut cursor,
        decode_path_vertex,
    )?;
    let damage_rectangles = read_items(
        header.damage_rect_count as usize,
        &mut cursor,
        decode_damage_rect,
    )?;

    Ok(SceneData {
        clips,
        quads,
        shadows,
        underlines,
        monochrome_sprites,
        polychrome_sprites,
        layers,
        path_fills,
        path_vertices,
        damage_rectangles,
    })
}

/// Reads the 64-byte header, rejecting unknown magic or version before any count is read.
fn decode_scene_header(cursor: &mut SceneCursor<'_>) -> Result<SceneHeader, CodecError> {
    let magic = cursor.read_u32()?;
    if magic != SCENE_MAGIC {
        return Err(CodecError::InvalidMagic {
            expected: SCENE_MAGIC,
            actual: magic,
        });
    }
    let version = cursor.read_u32()?;
    if version != SCENE_VERSION {
        return Err(CodecError::UnsupportedVersion {
            expected: SCENE_VERSION,
            actual: version,
        });
    }

    Ok(SceneHeader {
        magic,
        version,
        clip_count: cursor.read_u32()?,
        quad_count: cursor.read_u32()?,
        shadow_count: cursor.read_u32()?,
        underline_count: cursor.read_u32()?,
        mono_sprite_count: cursor.read_u32()?,
        poly_sprite_count: cursor.read_u32()?,
        layer_count: cursor.read_u32()?,
        path_fill_count: cursor.read_u32()?,
        path_vertex_count: cursor.read_u32()?,
        damage_rect_count: cursor.read_u32()?,
        reserved: [
            cursor.read_u32()?,
            cursor.read_u32()?,
            cursor.read_u32()?,
            cursor.read_u32()?,
        ],
    })
}

fn checked_scene_size(sections: &[(usize, usize)]) -> Result<usize, CodecError> {
    let mut total = size_of::<SceneHeader>();
    for &(count, item_size) in sections {
        let bytes = count
            .checked_mul(item_size)
            .ok_or(CodecError::LengthOverflow { stream: "scene" })?;
        total = total
            .checked_add(bytes)
            .ok_or(CodecError::LengthOverflow { stream: "scene" })?;
    }
    Ok(total)
}

fn read_items<T>(
    count: usize,
    cursor: &mut SceneCursor<'_>,
    mut decode_item: impl FnMut(&mut SceneCursor<'_>) -> Result<T, CodecError>,
) -> Result<Vec<T>, CodecError> {
    let mut output = Vec::with_capacity(count);
    for _ in 0..count {
        output.push(decode_item(cursor)?);
    }
    Ok(output)
}
