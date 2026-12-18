//! Retained-update smokes: presenting the fast path's partial damage over the previous frame gives
//! the pixels of a full redraw.
//!
//! `tests/memo_deps_smoke.clvr`, `tests/drag_drop_memo_smoke.clvr` and
//! `tests/text_parity_smoke.clvr` step a retained (`uiStepFast`) and a rebuilt (`uiStepNaive`)
//! runtime side by side, and their `*Scenarios` function records the GpuScene stream of every step
//! in a `Buf<TracedStep>`. This test stages each smoke file as `src/main.clvr` of a temporary package
//! that depends on this checkout, appends [`TRACE_MAIN`], which runs the scenarios and writes every
//! traced step as `<sequence>-<frame>-fast.scene` and `<sequence>-<frame>-naive.scene`, and runs it
//! with `clever run`. The smoke files themselves stay free of `main` and I/O. For each sequence it
//! presents the fast scenes in order on one [`SoftwareRenderer`] surface through
//! [`SoftwareRenderer::render_incremental`], which redraws only the merged damage rectangles when a
//! frame carries them, and compares that surface with a full redraw of the naive scene. It also
//! checks that every pixel a frame with damage rectangles changes against the previous full redraw
//! lies inside those rectangles.
//!
//! The Clever side already checks that both paths draw the same primitives
//! (`sceneStreamsDrawEqual`) and that the damage metadata is consistent: the naive frame is a full
//! redraw without damage rectangles, and a fast frame without damage rectangles is a full redraw or
//! draws exactly what the previous fast frame drew. So treating a fast frame without damage
//! rectangles as a full redraw here, as the hosts do, loses nothing.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use cuju_platform::{DamageRect, GlyphAtlas, Renderer, SceneData, SurfaceSize, decode_scene};

use crate::tests::support::make_temp_dir;
use crate::{MonospaceTextSystem, SoftwareRenderer, compare_images};

/// Clear color of every presented frame. Damage semantics do not depend on it as long as it is the
/// same for every frame; an opaque color that no control uses makes stale pixels stand out.
const CLEAR_RGBA: [f32; 4] = [0.85, 0.2, 0.65, 1.0];

/// Upper bound for one `clever run ... main` (the smokes take a few seconds each).
const SMOKE_TIMEOUT: Duration = Duration::from_secs(900);

/// Appended to a staged smoke file; `SCENARIOS` names its `*Scenarios(trace: &mut Buf<TracedStep>)`
/// function. Prints the smoke result (`1` on success), then writes every traced step under the `Fs`
/// root (`--root`). Exits 2 when a scene file cannot be written in full.
const TRACE_MAIN: &str = r#"

// Appended by native/cuju-testing/src/tests/retained_damage_pixels.rs.
private fun writeSceneFile(fs: &mut Fs, name: String, scene: &Bytes): Bool {
  val path = name.utf8
  val handle = fs.open(path, 1u64)
  if (handle == 0u64) { return false }
  val written = fs.write(handle, scene)
  { val _ = fs.close(handle) }
  written == scene.len
}

fun main(io: Io): U8 {
  val (out, _, _, fs, _, _, _, _) = io
  var trace = Buf<TracedStep>()
  val result = SCENARIOS(trace)
  out.println("$result")
  for (i in 0u64 until trace.len) {
    val step = trace[i].share()
    val prefix = "${step.sequence}-${step.frame}"
    if (!writeSceneFile(fs, "$prefix-fast.scene", step.fast)) { return 2u8 }
    if (!writeSceneFile(fs, "$prefix-naive.scene", step.naive)) { return 2u8 }
  }
  0u8
}
"#;

/// A smoke file under `tests/` and its scenarios function.
#[derive(Clone, Copy, Debug)]
struct Smoke {
    file: &'static str,
    scenarios: &'static str,
}

#[test]
fn memo_deps_smoke_partial_redraw_matches_full_redraw() {
    let report = check_smoke(Smoke {
        file: "memo_deps_smoke.clvr",
        scenarios: "depsScenarios",
    });
    // Slot run (6 frames) and design-token run (3 frames).
    assert_eq!(report.sequences, 2, "{report:?}");
    assert_eq!(report.frames, 9, "{report:?}");
    report.assert_exercised_partial_redraw();
}

#[test]
fn drag_drop_memo_smoke_partial_redraw_matches_full_redraw() {
    let report = check_smoke(Smoke {
        file: "drag_drop_memo_smoke.clvr",
        scenarios: "dragDropMemoScenarios",
    });
    // Initial, idle, hover, press, drag over, drop, completion, after, external drop.
    assert_eq!(report.sequences, 1, "{report:?}");
    assert_eq!(report.frames, 9, "{report:?}");
    report.assert_exercised_partial_redraw();
}

#[test]
fn text_parity_smoke_partial_redraw_matches_full_redraw() {
    let report = check_smoke(Smoke {
        file: "text_parity_smoke.clvr",
        scenarios: "textParityScenarios",
    });
    // GpuScene runs of the all-controls page (3 frames) and the memoized text page (9 frames).
    assert_eq!(report.sequences, 2, "{report:?}");
    assert_eq!(report.frames, 12, "{report:?}");
    report.assert_exercised_partial_redraw();
}

/// What the presented sequences of one smoke exercised.
#[derive(Debug, Default)]
struct SmokeReport {
    smoke: &'static str,
    sequences: usize,
    frames: usize,
    /// Fast frames with damage rectangles.
    damaged_frames: usize,
    /// Damaged frames that `render_incremental` actually redrew in part.
    partial_redraws: usize,
    /// Partial redraws whose full redraw differs from the previous frame's.
    changed_partial_redraws: usize,
    /// Changed partial redraws presented again with stale damage, which the parity check caught.
    stale_damage_probes: usize,
}

impl SmokeReport {
    /// The smoke must have presented a partial redraw that changed pixels, and the stale-damage
    /// probe must have caught it; otherwise the parity check would hold for any damage rectangles.
    fn assert_exercised_partial_redraw(&self) {
        assert!(
            self.partial_redraws > 0
                && self.changed_partial_redraws > 0
                && self.stale_damage_probes > 0,
            "{}: no partial redraw changed pixels, so the check proves nothing: {self:?}",
            self.smoke
        );
    }
}

/// One step of a sequence: the fast and the naive scene stream.
#[derive(Default)]
struct TracedStep {
    fast: Option<Vec<u8>>,
    naive: Option<Vec<u8>>,
}

fn check_smoke(smoke: Smoke) -> SmokeReport {
    let work_directory = make_temp_dir(&format!("retained_{}", smoke.scenarios));
    let scene_directory = work_directory.0.join("scenes");
    fs::create_dir_all(&scene_directory).expect("create scene directory");
    let entry = stage_trace_package(smoke, &work_directory.0.join("package"));
    run_trace_main(smoke.file, &entry, &scene_directory);
    let sequences = read_trace(smoke.file, &scene_directory);
    let mut report = SmokeReport {
        smoke: smoke.file,
        sequences: sequences.len(),
        ..SmokeReport::default()
    };
    for (sequence, steps) in &sequences {
        check_sequence(
            &format!("{} sequence {sequence}", smoke.file),
            steps,
            &mut report,
        );
    }
    report
}

/// Writes a package that depends on this checkout, with `smoke` plus [`TRACE_MAIN`] as
/// `src/main.clvr`; returns that entry.
fn stage_trace_package(smoke: Smoke, package: &Path) -> PathBuf {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root");
    let repository_text = repository.to_str().expect("UTF-8 repository path");
    assert!(
        !repository_text.contains(['"', '\\']),
        "repository path {repository_text:?} needs TOML escaping"
    );
    let source_directory = package.join("src");
    fs::create_dir_all(&source_directory).expect("create staged package");
    // The `clever` launcher picks its version from the nearest `clever-toolchain`.
    fs::copy(
        repository.join("clever-toolchain"),
        package.join("clever-toolchain"),
    )
    .expect("copy clever-toolchain");
    fs::write(
        package.join("clever.toml"),
        format!(
            "[package]\nname = \"retained_trace\"\n\n[deps]\ncuju = {{ path = \"{repository_text}\" }}\n"
        ),
    )
    .expect("write clever.toml");
    let smoke_source =
        fs::read_to_string(repository.join("tests").join(smoke.file)).expect("read smoke source");
    let entry = source_directory.join("main.clvr");
    fs::write(
        &entry,
        smoke_source + &TRACE_MAIN.replace("SCENARIOS", smoke.scenarios),
    )
    .expect("write staged main.clvr");
    entry
}

/// Runs `clever run <entry> main --root <scene_directory>` and checks that the smoke passed.
fn run_trace_main(smoke: &str, entry: &Path, scene_directory: &Path) {
    let clever_binary = env::var("CUJU_CLEVER_BIN")
        .ok()
        .filter(|raw| !raw.trim().is_empty())
        .unwrap_or_else(|| String::from("clever"));
    let (mut command, entry) =
        cuju_abi::clever_command(&clever_binary, entry).expect("prepare clever");
    command
        .arg("run")
        .arg(&entry)
        .arg("main")
        .arg("--root")
        .arg(scene_directory)
        // `main(io: Io)` gets this process's input; without it, `clever run` waits for stdin.
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (success, stdout, stderr) = run_with_timeout(command, SMOKE_TIMEOUT, smoke);
    let result = stdout.lines().last().unwrap_or_default().trim();
    assert!(
        success && result == "1",
        "{smoke}: staged `clever run ... main` failed (smoke result {result:?}).\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

fn run_with_timeout(
    mut command: Command,
    timeout: Duration,
    label: &str,
) -> (bool, String, String) {
    let mut child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{label}: cannot start clever: {error}"));
    let mut stdout_pipe = child.stdout.take().expect("piped stdout");
    let mut stderr_pipe = child.stderr.take().expect("piped stderr");
    let stdout_reader = thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout_pipe.read_to_string(&mut text);
        text
    });
    let stderr_reader = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr_pipe.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for clever") {
            break status;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{label}: clever did not finish within {timeout:?}");
        }
        thread::sleep(Duration::from_millis(50));
    };
    let stdout = stdout_reader.join().expect("stdout reader");
    let stderr = stderr_reader.join().expect("stderr reader");
    (status.success(), stdout, stderr)
}

/// Groups the scene files by sequence and frame, and checks that every sequence has both scenes of
/// every frame from 0 on.
fn read_trace(smoke: &str, directory: &Path) -> BTreeMap<u32, Vec<TracedStep>> {
    let mut sequences: BTreeMap<u32, BTreeMap<u32, TracedStep>> = BTreeMap::new();
    for entry in fs::read_dir(directory).expect("read scene directory") {
        let path = entry.expect("scene directory entry").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let stem = name
            .strip_suffix(".scene")
            .unwrap_or_else(|| panic!("{smoke}: unexpected file {name}"));
        let mut parts = stem.splitn(3, '-');
        let (Some(sequence), Some(frame), Some(path_kind)) = (
            parts.next().and_then(|part| part.parse::<u32>().ok()),
            parts.next().and_then(|part| part.parse::<u32>().ok()),
            parts.next(),
        ) else {
            panic!("{smoke}: unexpected file {name}");
        };
        let bytes = fs::read(&path).expect("read scene file");
        let step = sequences
            .entry(sequence)
            .or_default()
            .entry(frame)
            .or_default();
        let slot = match path_kind {
            "fast" => &mut step.fast,
            "naive" => &mut step.naive,
            _ => panic!("{smoke}: unexpected file {name}"),
        };
        assert!(slot.replace(bytes).is_none(), "{smoke}: duplicate {name}");
    }
    assert!(!sequences.is_empty(), "{smoke}: main wrote no scenes");
    sequences
        .into_iter()
        .map(|(sequence, frames)| {
            let steps: Vec<TracedStep> = frames
                .into_iter()
                .enumerate()
                .map(|(index, (frame, step))| {
                    assert_eq!(
                        frame as usize, index,
                        "{smoke}: sequence {sequence} skips frame {index}"
                    );
                    assert!(
                        step.fast.is_some() && step.naive.is_some(),
                        "{smoke}: sequence {sequence} frame {frame} lacks a scene"
                    );
                    step
                })
                .collect();
            (sequence, steps)
        })
        .collect()
}

/// Surface size of a scene: clip 0 is the root clip, spanning the physical viewport at the origin.
fn scene_surface_size(label: &str, scene: &SceneData) -> SurfaceSize {
    let root = scene
        .clips
        .first()
        .unwrap_or_else(|| panic!("{label}: scene has no root clip"));
    let [x, y, width, height] = root.bounds;
    assert!(
        x == 0.0
            && y == 0.0
            && width >= 1.0
            && height >= 1.0
            && width.fract() == 0.0
            && height.fract() == 0.0,
        "{label}: root clip {:?} is not a whole-pixel viewport at the origin",
        root.bounds
    );
    SurfaceSize {
        width: width as u32,
        height: height as u32,
    }
}

fn decode(label: &str, bytes: Option<&Vec<u8>>) -> SceneData {
    let bytes = bytes.unwrap_or_else(|| panic!("{label}: missing scene"));
    decode_scene(bytes).unwrap_or_else(|error| panic!("{label}: cannot decode scene: {error:?}"))
}

fn check_sequence(label: &str, steps: &[TracedStep], report: &mut SmokeReport) {
    let first_naive = decode(label, steps[0].naive.as_ref());
    let size = scene_surface_size(label, &first_naive);
    let byte_length = size.width as usize * size.height as usize * 4;

    let mut text_system = MonospaceTextSystem::new();
    // Presents the fast frames incrementally, like a host.
    let mut presenter = SoftwareRenderer::default();
    presenter.resize(size).expect("resize presenter");
    let mut presenter_atlas = GlyphAtlas::new();
    // Redraws every naive frame in full.
    let mut reference = SoftwareRenderer::default();
    reference.resize(size).expect("resize reference");
    let mut reference_atlas = GlyphAtlas::new();

    let mut previous_full: Option<Vec<u8>> = None;
    let mut previous_naive: Option<SceneData> = None;
    let mut probed = false;
    for (frame, step) in steps.iter().enumerate() {
        let frame_label = format!("{label} frame {frame}");
        let mut fast = decode(&frame_label, step.fast.as_ref());
        let mut naive = decode(&frame_label, step.naive.as_ref());
        assert_eq!(
            scene_surface_size(&frame_label, &fast),
            size,
            "{frame_label}: fast size"
        );
        assert_eq!(
            scene_surface_size(&frame_label, &naive),
            size,
            "{frame_label}: naive size"
        );
        assert!(
            naive.damage_rectangles.is_empty(),
            "{frame_label}: a full rebuild must not carry damage rectangles"
        );
        assert!(
            frame > 0 || fast.damage_rectangles.is_empty(),
            "{frame_label}: the first frame has no previous surface to damage"
        );
        let damage = fast.damage_rectangles.clone();
        let unresolved_naive = naive.clone();

        presenter_atlas
            .resolve_scene_glyphs(&mut fast, &mut text_system, &mut presenter)
            .expect("resolve fast glyphs");
        reference_atlas
            .resolve_scene_glyphs(&mut naive, &mut text_system, &mut reference)
            .expect("resolve naive glyphs");

        let partial = presenter
            .render_incremental(&fast, CLEAR_RGBA)
            .expect("present fast frame");
        assert!(
            !partial || !damage.is_empty(),
            "{frame_label}: partial redraw without damage rectangles"
        );
        let mut full = vec![0u8; byte_length];
        reference
            .render_to_pixels(&naive, size, CLEAR_RGBA, &mut full)
            .expect("redraw naive frame");

        let parity = compare_images(
            &full,
            presenter.surface_pixels(),
            size.width,
            size.height,
            0,
        );
        assert!(
            parity.is_match(),
            "{frame_label}: presenting the fast frame ({} damage rectangles {damage:?}, partial {partial}) \
             over the previous frame differs from a full redraw: {parity}",
            damage.len()
        );

        if !damage.is_empty() {
            report.damaged_frames += 1;
            let previous = previous_full
                .as_deref()
                .unwrap_or_else(|| panic!("{frame_label}: damage without a previous frame"));
            let changed =
                assert_changes_inside_damage(&frame_label, previous, &full, size, &damage);
            if partial {
                report.partial_redraws += 1;
                if changed > 0 {
                    report.changed_partial_redraws += 1;
                    if !probed {
                        let previous_scene = previous_naive
                            .as_ref()
                            .unwrap_or_else(|| panic!("{frame_label}: no previous naive scene"));
                        let current_scene = decode(&frame_label, step.fast.as_ref());
                        probe_stale_damage(
                            &frame_label,
                            size,
                            previous_scene,
                            current_scene,
                            previous,
                            &full,
                        );
                        report.stale_damage_probes += 1;
                        probed = true;
                    }
                }
            }
        }
        report.frames += 1;
        previous_full = Some(full);
        previous_naive = Some(unresolved_naive);
    }
}

/// Negative control: presents `current` over `previous` again, on a fresh renderer, with its damage
/// replaced by one pixel that did not change, and asserts that the result differs from the full
/// redraw `current_full`. Shows that the parity check above catches damage that misses changes.
fn probe_stale_damage(
    label: &str,
    size: SurfaceSize,
    previous: &SceneData,
    mut current: SceneData,
    previous_full: &[u8],
    current_full: &[u8],
) {
    let width = size.width as usize;
    let unchanged = previous_full
        .as_chunks::<4>()
        .0
        .iter()
        .zip(current_full.as_chunks::<4>().0)
        .rposition(|(before, after)| before == after)
        .unwrap_or_else(|| panic!("{label}: every pixel changed"));
    let stale_damage = DamageRect {
        x: (unchanged % width) as i32,
        y: (unchanged / width) as i32,
        width: 1,
        height: 1,
    };

    let mut text_system = MonospaceTextSystem::new();
    let mut probe = SoftwareRenderer::default();
    probe.resize(size).expect("resize probe");
    let mut probe_atlas = GlyphAtlas::new();
    let mut previous = previous.clone();
    previous.damage_rectangles.clear();
    probe_atlas
        .resolve_scene_glyphs(&mut previous, &mut text_system, &mut probe)
        .expect("resolve probe glyphs");
    assert!(
        !probe
            .render_incremental(&previous, CLEAR_RGBA)
            .expect("probe previous frame"),
        "{label}: the probe's first frame must be a full redraw"
    );
    current.damage_rectangles = vec![stale_damage];
    probe_atlas
        .resolve_scene_glyphs(&mut current, &mut text_system, &mut probe)
        .expect("resolve probe glyphs");
    assert!(
        probe
            .render_incremental(&current, CLEAR_RGBA)
            .expect("probe stale damage"),
        "{label}: the probe must redraw only its stale damage"
    );
    let stale = compare_images(
        current_full,
        probe.surface_pixels(),
        size.width,
        size.height,
        0,
    );
    assert!(
        !stale.is_match(),
        "{label}: presenting with stale damage {stale_damage:?} matched the full redraw, so the parity check cannot see missing damage"
    );
}

/// Asserts that every pixel that differs between two full redraws lies inside one of `damage`;
/// returns how many pixels differ.
fn assert_changes_inside_damage(
    label: &str,
    previous: &[u8],
    current: &[u8],
    size: SurfaceSize,
    damage: &[DamageRect],
) -> usize {
    let inside = |x: i64, y: i64| {
        damage.iter().any(|rectangle| {
            let left = i64::from(rectangle.x);
            let top = i64::from(rectangle.y);
            x >= left
                && y >= top
                && x < left + i64::from(rectangle.width)
                && y < top + i64::from(rectangle.height)
        })
    };
    let mut changed = 0usize;
    let width = size.width as usize;
    for (index, (before, after)) in previous
        .as_chunks::<4>()
        .0
        .iter()
        .zip(current.as_chunks::<4>().0)
        .enumerate()
    {
        if before == after {
            continue;
        }
        changed += 1;
        let (x, y) = ((index % width) as i64, (index / width) as i64);
        assert!(
            inside(x, y),
            "{label}: pixel ({x}, {y}) changed from {before:?} to {after:?} outside the damage rectangles {damage:?}"
        );
    }
    changed
}
