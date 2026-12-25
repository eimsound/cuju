use super::*;

#[test]
fn triple_buffered_drawable_tracker_merges_per_drawable_damage() {
    let size = SurfaceSize {
        width: 400,
        height: 300,
    };
    let clear = [0.1, 0.1, 0.12, 1.0];
    let mut tracker = DrawableDamageTracker::new();
    tracker.set_layer_identity(0xCAFE);
    let mut rectangles = Vec::new();

    let drawable_a = DrawableKey::new(0x1000, 101);
    let drawable_b = DrawableKey::new(0x2000, 102);
    let drawable_c = DrawableKey::new(0x3000, 103);

    let frame_1 = tracker.begin_frame(size, clear, &[]);
    assert_eq!(
        tracker.plan_for_drawable(drawable_a, size, &[], &mut rectangles),
        DamagePlan::Full
    );
    tracker.mark_drawable_rendered(drawable_a, frame_1);

    let frame_2 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 10,
            y: 10,
            width: 30,
            height: 20,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable_b, size, &[], &mut rectangles),
        DamagePlan::Full
    );
    tracker.mark_drawable_rendered(drawable_b, frame_2);

    let frame_3 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 200,
            y: 150,
            width: 40,
            height: 30,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable_a, size, &[], &mut rectangles),
        DamagePlan::Partial
    );
    assert_eq!(rectangles.len(), 2);
    let scissors = DrawableDamageTracker::to_mtl_scissors(&rectangles, size);
    assert_eq!(scissors.len(), 2);
    tracker.mark_drawable_rendered(drawable_a, frame_3);

    let frame_4 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 12,
            y: 12,
            width: 10,
            height: 10,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable_c, size, &[], &mut rectangles),
        DamagePlan::Full
    );
    tracker.mark_drawable_rendered(drawable_c, frame_4);

    let _frame_5 = tracker.begin_frame(
        size,
        [0.2, 0.2, 0.2, 1.0],
        &[DamageRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable_a, size, &[], &mut rectangles),
        DamagePlan::Full
    );
    assert_eq!(tracker.tracked_drawable_count(), 0);
}

#[test]
fn recycled_pointer_missing_backing_id_and_layer_switch_force_full_redraw() {
    let size = SurfaceSize {
        width: 300,
        height: 200,
    };
    let clear = [0.0, 0.0, 0.0, 1.0];
    let mut tracker = DrawableDamageTracker::new();
    tracker.set_layer_identity(0xAA01);
    let mut rectangles = Vec::new();

    let original = DrawableKey::new(0x5000, 42);
    let frame_1 = tracker.begin_frame(size, clear, &[]);
    tracker.mark_drawable_rendered(original, frame_1);

    // Same virtual address, NEW backing IOSurface ID (freed & reallocated texture): MUST be Full!
    let recycled_pointer = DrawableKey::new(0x5000, 43);
    let frame_2 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 10,
            y: 10,
            width: 20,
            height: 20,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(recycled_pointer, size, &[], &mut rectangles),
        DamagePlan::Full
    );
    tracker.mark_drawable_rendered(recycled_pointer, frame_2);

    // Missing backing ID (0) must never allow partial redraw.
    let unbacked = DrawableKey::new(0x5000, 0);
    let _frame_3 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 10,
            y: 10,
            width: 20,
            height: 20,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(unbacked, size, &[], &mut rectangles),
        DamagePlan::Full
    );

    // Layer change invalidates all remembered drawables immediately.
    let previous_generation = tracker.generation();
    tracker.set_layer_identity(0xBB02);
    assert_ne!(tracker.generation(), previous_generation);
    assert_eq!(tracker.tracked_drawable_count(), 0);
    assert_eq!(tracker.drawable_frame_id(recycled_pointer), 0);
}

#[test]
fn backdrop_blur_overlap_expands_damage_and_caps_at_16_rects() {
    let size = SurfaceSize {
        width: 800,
        height: 600,
    };
    let clear = [0.0, 0.0, 0.0, 1.0];
    let mut tracker = DrawableDamageTracker::new();
    let mut rectangles = Vec::new();
    let drawable = DrawableKey::new(0x4200, 7);

    let frame_1 = tracker.begin_frame(size, clear, &[]);
    tracker.mark_drawable_rendered(drawable, frame_1);

    let blur_composite = LayerComposite {
        layer: 0,
        bounds: [100.0, 100.0, 80.0, 60.0],
        backdrop_sigma: 6.0,
        flags: LayerComposite::BACKDROP_FLAG,
        ..LayerComposite::default()
    };
    let frame_2 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 110,
            y: 110,
            width: 10,
            height: 10,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable, size, &[blur_composite], &mut rectangles),
        DamagePlan::Partial
    );
    assert_eq!(rectangles.len(), 1);
    assert!(rectangles[0].x <= 80 && rectangles[0].width >= 120);
    tracker.mark_drawable_rendered(drawable, frame_2);

    let many: Vec<DamageRect> = (0..24)
        .map(|index| DamageRect {
            x: (index % 6) * 100,
            y: (index / 6) * 100,
            width: 10,
            height: 10,
        })
        .collect();
    let frame_3 = tracker.begin_frame(size, clear, &many);
    assert_eq!(
        tracker.plan_for_drawable(drawable, size, &[], &mut rectangles),
        DamagePlan::Partial
    );
    assert!(rectangles.len() <= MAX_DAMAGE_RECTS);
    tracker.mark_drawable_rendered(drawable, frame_3);

    let _frame_4 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: 0,
            y: 0,
            width: 780,
            height: 580,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable, size, &[], &mut rectangles),
        DamagePlan::Full
    );
}

#[test]
fn extreme_damage_rects_do_not_overflow_and_eviction_bounds_drawables() {
    let size = SurfaceSize {
        width: 100,
        height: 70,
    };
    let clear = [0.0, 0.0, 0.0, 1.0];
    let mut tracker = DrawableDamageTracker::new();
    let mut rectangles = Vec::new();
    let drawable = DrawableKey::new(0x100, 1);

    let frame_1 = tracker.begin_frame(size, clear, &[]);
    tracker.mark_drawable_rendered(drawable, frame_1);

    let _frame_2 = tracker.begin_frame(
        size,
        clear,
        &[DamageRect {
            x: -10,
            y: -10,
            width: u32::MAX,
            height: u32::MAX,
        }],
    );
    assert_eq!(
        tracker.plan_for_drawable(drawable, size, &[], &mut rectangles),
        DamagePlan::Full
    );

    for index in 1usize..=12 {
        let frame_id = tracker.begin_frame(size, clear, &[]);
        tracker.mark_drawable_rendered(DrawableKey::new(index * 0x100, index as u64), frame_id);
    }
    assert!(tracker.tracked_drawable_count() <= MAX_TRACKED_DRAWABLES);
    assert_eq!(tracker.drawable_frame_id(DrawableKey::default()), 0);
}
