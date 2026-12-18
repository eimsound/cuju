//! GPU Scene binary contract and POD primitive structs matching `Fuju.wgsl`.

mod codec;
mod frame;
mod layout;
mod primitives;
mod records;

pub use codec::{
    SCENE_MAGIC, SCENE_VERSION, SceneData, SceneHeader, decode_scene, encode_scene,
    encode_scene_into,
};
pub use frame::{
    FRAME_DELAY_NONE, FrameFlags, FrameHeader, PROTOCOL_VERSION, RENDER_FLAG_DISABLE_MEMO,
    RENDER_FLAG_DISABLE_PATCH, RENDER_FLAG_FORCE_FULL_REBUILD, RENDER_MODE_MASK, RenderMode,
};
pub use primitives::{
    ClipRect, DamageRect, GpuPathFill, LayerComposite, MonoSprite, PATH_FILL_RULE_EVEN_ODD,
    PATH_FILL_RULE_NONZERO, PathFill, PathVertex, PolySprite, Quad, Shadow, Underline,
    VIRTUAL_FONT_TEX_BOLD, VIRTUAL_FONT_TEX_MONO_BOLD, VIRTUAL_FONT_TEX_MONO_REGULAR,
    VIRTUAL_FONT_TEX_REGULAR,
};
