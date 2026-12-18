//! Visual inspector overlay composed onto `SceneData`, backed by CleverLang
//! (`native/cuju-testing/clever/src/inspector/overlay.clvr`).

use cuju_platform::{ClipRect, DamageRect, Quad, SceneData};

use crate::clever_ffi;
use crate::inspector::model::{InspectorNodeStatus, InspectorSnapshot};

/// Composes visual UI Inspector overlays directly onto `scene` (compatible with both
/// [`crate::SoftwareRenderer`] and `cuju-vulkan`):
/// - Bounding-box border [`Quad`]s with distinct colors for retained, rebuilt, and selected nodes.
/// - Semi-transparent heat-colored [`Quad`]s for active [`DamageHeatmap`] regions.
///
/// All emitted quads are clipped to the viewport and sanitized against non-finite or zero bounds.
///
/// [`DamageHeatmap`]: crate::DamageHeatmap
pub fn compose_inspector_overlay(
    scene: &mut SceneData,
    snapshot: &InspectorSnapshot,
    selected_node_id: Option<u64>,
    show_bounds: bool,
    show_damage_heatmap: bool,
    scale: f32,
) {
    let viewport_width = snapshot.metrics.viewport_width;
    let viewport_height = snapshot.metrics.viewport_height;
    if viewport_width == 0
        || viewport_height == 0
        || (!show_bounds && !show_damage_heatmap && selected_node_id.is_none())
    {
        return;
    }

    let max_quads = (if show_damage_heatmap {
        snapshot.heatmap.len()
    } else {
        0
    })
    .saturating_add(if show_bounds {
        snapshot.nodes.len()
    } else {
        0
    })
    .saturating_add(usize::from(selected_node_id.is_some()));
    if max_quads == 0 {
        return;
    }

    let snapshot_wire = encode_overlay_snapshot_wire(snapshot);
    let clip_index = scene.clips.len() as u32;
    let start_order = clever_ffi::insp_next_scene_order(
        &scene.quads,
        &scene.shadows,
        &scene.underlines,
        &scene.monochrome_sprites,
        &scene.polychrome_sprites,
        &scene.layers,
        &scene.path_fills,
    );

    let zero_quad = Quad {
        order: 0,
        clip: 0,
        layer: 0,
        reserved1: 0,
        bounds: [0.0; 4],
        background: [0.0; 4],
        border_color: [0.0; 4],
        corner_radii: [0.0; 4],
        border_widths: [0.0; 4],
    };
    let mut output_quads = vec![zero_quad; max_quads];
    let emitted = clever_ffi::insp_compose_overlay(
        &snapshot_wire,
        selected_node_id,
        show_bounds,
        show_damage_heatmap,
        scale,
        clip_index,
        start_order,
        &mut output_quads,
    ) as usize;

    if emitted == 0 {
        return;
    }

    let width = viewport_width as f32;
    let height = viewport_height as f32;
    scene.clips.push(ClipRect {
        bounds: [0.0, 0.0, width, height],
        corner_radii: [0.0; 4],
        transform: [1.0, 0.0, 0.0],
        clip_flags: 0,
    });
    scene
        .quads
        .extend_from_slice(&output_quads[..emitted.min(output_quads.len())]);

    // Ensure incremental renderers repaint overlay areas when partial damage is active.
    if !scene.damage_rectangles.is_empty() {
        scene.damage_rectangles.push(DamageRect {
            x: 0,
            y: 0,
            width: viewport_width,
            height: viewport_height,
        });
    }
}

fn encode_overlay_snapshot_wire(snapshot: &InspectorSnapshot) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(
        24 + snapshot.heatmap.len() * 20
            + snapshot.root_children.len() * 8
            + snapshot.nodes.len() * 40,
    );
    buffer.extend_from_slice(&snapshot.metrics.viewport_width.to_le_bytes());
    buffer.extend_from_slice(&snapshot.metrics.viewport_height.to_le_bytes());

    buffer.extend_from_slice(&(snapshot.heatmap.len() as u32).to_le_bytes());
    for entry in &snapshot.heatmap {
        buffer.extend_from_slice(&entry.rectangle.x.to_le_bytes());
        buffer.extend_from_slice(&entry.rectangle.y.to_le_bytes());
        buffer.extend_from_slice(&entry.rectangle.width.to_le_bytes());
        buffer.extend_from_slice(&entry.rectangle.height.to_le_bytes());
        buffer.extend_from_slice(&entry.heat.to_bits().to_le_bytes());
    }

    buffer.extend_from_slice(&(snapshot.root_children.len() as u32).to_le_bytes());
    for &root_id in &snapshot.root_children {
        buffer.extend_from_slice(&root_id.to_le_bytes());
    }

    buffer.extend_from_slice(&(snapshot.nodes.len() as u32).to_le_bytes());
    for node in snapshot.nodes.values() {
        buffer.extend_from_slice(&node.node_id.to_le_bytes());
        buffer.push(match node.status {
            InspectorNodeStatus::Rebuilt => 0,
            InspectorNodeStatus::Retained => 1,
        });
        for &coordinate in &node.bounds {
            buffer.extend_from_slice(&coordinate.to_bits().to_le_bytes());
        }
        buffer.extend_from_slice(&(node.children.len() as u32).to_le_bytes());
        for &child_id in &node.children {
            buffer.extend_from_slice(&child_id.to_le_bytes());
        }
    }
    buffer
}
