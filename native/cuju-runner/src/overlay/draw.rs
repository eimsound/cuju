//! Scene primitives shared by the overlays: draw-order scan.

use cuju_platform::SceneData;

pub(super) fn next_scene_order(scene: &SceneData) -> u32 {
    let mut max_order = 0u32;
    for primitive in &scene.quads {
        max_order = max_order.max(primitive.order);
    }
    for primitive in &scene.shadows {
        max_order = max_order.max(primitive.order);
    }
    for primitive in &scene.underlines {
        max_order = max_order.max(primitive.order);
    }
    for primitive in &scene.monochrome_sprites {
        max_order = max_order.max(primitive.order);
    }
    for primitive in &scene.polychrome_sprites {
        max_order = max_order.max(primitive.order);
    }
    for primitive in &scene.layers {
        max_order = max_order.max(primitive.order);
    }
    for primitive in &scene.path_fills {
        max_order = max_order.max(primitive.order);
    }
    max_order.saturating_add(1)
}
