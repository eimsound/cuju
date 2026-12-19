#!/usr/bin/env bash
# Linux core verification for Cuju, from a clean checkout with no sibling repositories.
#
#   scripts/verify.sh               # every core step, in order, stopping at the first failure
#   scripts/verify.sh STEP...       # only these steps, in the order given
#   scripts/verify.sh --list        # print the steps
#
# Core steps (the default, in this order):
#   prereqs  tools and system libraries this script needs
#   fmt      clever fmt --check on every tracked .clvr file
#   check    clever check, one file per process, on .clvr files under src tests examples native
#            (cuju-i18n needs a sibling clever-i18n and web/tests/a11y_app.clvr needs a staged
#            package, so both are left to the opt-in external job in .agents/docs/release-verification.md)
#   smoke    scripts/smoke.sh (every smoke must exit 0 and print exactly 1)
#   deps     dependency guard over the workspace and the cuju-host-bridge manifest
#   clippy   cargo clippy --locked, workspace, all targets, -D warnings
#   bridge   cargo test --locked for native/cuju-host-bridge (outside the workspace)
#   test     cargo test --locked, whole workspace, with skip-notice accounting (no sibling
#            repositories needed: without clever-hot-reload the CLI end-to-end test skips its hot
#            reload step with a counted SKIPPED notice)
#   web      npm --prefix web test
# Opt-in steps (never run by default):
#   ignored  cargo test -p cuju-runner -- --ignored (full Gallery hot-reload E2E; slow)
#
# Environment:
#   CUJU_VERIFY_STRICT=1        full P7 live mode, zero skips: requires WAYLAND_DISPLAY,
#                               dbus-daemon and clever-hot-reload (CUJU_HOT_RELOAD_BIN, else the
#                               sibling ../clever-hot-reload/build/clever-hot-reload, else PATH:
#                               the lookup `cuju dev` uses). The test step exports
#                               CUJU_REQUIRE_WAYLAND=1, CUJU_REQUIRE_HEADLESS_SURFACE=1 and
#                               CUJU_REQUIRE_HOT_RELOAD=1, so a missing Wayland session,
#                               VK_EXT_headless_surface or clever-hot-reload fails its test, and
#                               must print zero skip notices
#   CUJU_VERIFY_REQUIRE_DBUS=1  dbus-daemon must be installed and the D-Bus restart tests must not skip
#   CUJU_VERIFY_JOBS            parallel clever check processes (default: min(nproc, 4))
#   CUJU_VERIFY_LOG_DIR         keep step logs in a unique `verify-run.XXXXXX` subdirectory here
#                               (relative to the calling directory; pre-existing files are never
#                               modified or deleted; default: a temporary directory under TMPDIR,
#                               itself relative to the calling directory, removed on success)
#   CUJU_SMOKE_JOBS, CUJU_SMOKE_TIMEOUT   passed through to scripts/smoke.sh
#   CUJU_TIMEOUT_<STEP>         per-command timeout in seconds, e.g. CUJU_TIMEOUT_TEST=5400
#   CLEVER, CUJU_CLEVER_BIN     which clever to run; see "Which clever runs" in scripts/smoke.sh
#
# Clever: every step but `deps` builds or runs Clever code, so before the first such step the
# driver resolves one clever with `scripts/smoke.sh --resolve-clever` (CLEVER, else
# CUJU_CLEVER_BIN, else `clever` on PATH; relative paths against the calling directory; the clever
# toolchain shim is replaced by the toolchain binary it selects for this repository; both set and
# resolving to different files is an error) and checks its version against ./clever-toolchain,
# whichever steps were asked for. Every step then runs that same toolchain binary: CLEVER and
# CUJU_CLEVER_BIN (read by the Rust crates) are set to its absolute path, and a directory holding
# only a `clever` link to it is put first on PATH for the Web and CLI tests that run a bare
# `clever`, so a test package in a temporary directory runs the pinned version too.
# CLEVER_TOOLCHAIN, CLEVER_TOOLCHAIN_VERSION and CLEVER_STD are cleared for the same reason.
set -euo pipefail

caller_dir=$PWD
repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd -- "$repo_root"

CORE_STEPS=(prereqs fmt check smoke deps clippy bridge test web)
OPT_IN_STEPS=(ignored)

WORKSPACE_MANIFEST=native/Cargo.toml
BRIDGE_MANIFEST=native/cuju-host-bridge/Cargo.toml
CHECK_ROOTS=(src tests examples native)
PROHIBITED_DEPENDENCIES='winit|wgpu|x11|xcb|naga|tokio|zeno'

strict=${CUJU_VERIFY_STRICT:-0}
require_dbus=${CUJU_VERIFY_REQUIRE_DBUS:-0}
if [ "$strict" = 1 ]; then require_dbus=1; fi
default_jobs=$(nproc 2>/dev/null || echo 1)
if [ "$default_jobs" -gt 4 ]; then default_jobs=4; fi
jobs=${CUJU_VERIFY_JOBS:-$default_jobs}

die() { echo "verify: $*" >&2; exit 1; }
note() { echo "verify: $*"; }

# A positive integer without a leading zero: `xargs -P 00` means unlimited, `timeout 00` none.
positive() { case "$1" in '' | *[!0-9]* | 0*) return 1 ;; esac; }

positive "$jobs" || die "CUJU_VERIFY_JOBS must be a positive integer (got '$jobs')"
case "$strict" in 0 | 1) ;; *) die "CUJU_VERIFY_STRICT must be 0 or 1 (got '$strict')" ;; esac
case "$require_dbus" in 0 | 1) ;; *) die "CUJU_VERIFY_REQUIRE_DBUS must be 0 or 1 (got '$require_dbus')" ;; esac

# Per-command timeout for a step: CUJU_TIMEOUT_<STEP>, else the default given.
step_timeout() {
  local name="CUJU_TIMEOUT_${1^^}"
  local value=${!name:-$2}
  positive "$value" || die "$name must be a positive integer (got '$value')"
  echo "$value"
}

# Files with an extension under the given roots, NUL-separated: tracked plus untracked files that
# are not ignored, so build output never counts. When this tree is not the top of its own git
# work tree (a `git archive` export, also one unpacked inside another repository), every such
# file under the roots outside build-output directories.
list_files() {
  local extension=$1 root
  shift
  local pathspecs=()
  for root in "$@"; do pathspecs+=("$root/*.$extension"); done
  if [ "$(git rev-parse --show-toplevel 2>/dev/null)" = "$repo_root" ]; then
    git ls-files -z --cached --others --exclude-standard -- "${pathspecs[@]}" \
      | while IFS= read -r -d '' file; do
          # skip tracked files deleted in the work tree
          if [ -f "$file" ]; then printf '%s\0' "$file"; fi
        done
  else
    find "$@" \( -name target -o -name node_modules -o -name .clever -o -name out \) -prune \
      -o -type f -name "*.$extension" -print0
  fi
}

# Whether the shared library $1 (by soname) is installed where the dynamic loader finds it.
have_shared_library() {
  local ldconfig directory
  for ldconfig in ldconfig /sbin/ldconfig /usr/sbin/ldconfig; do
    if command -v "$ldconfig" >/dev/null 2>&1 && "$ldconfig" -p 2>/dev/null | awk -v name="$1" '$1 == name { found = 1 } END { exit !found }'; then
      return 0
    fi
  done
  for directory in /usr/lib/x86_64-linux-gnu /usr/lib/aarch64-linux-gnu /usr/lib64 /usr/lib /usr/local/lib; do
    if [ -e "$directory/$1" ]; then return 0; fi
  done
  return 1
}

# Count libtest skip notices: Wayland, Vulkan and the CLI end-to-end hot reload step print
# `SKIPPED <test>: ...`, D-Bus prints `skipped: dbus-daemon ...`. The pattern needs `skipped` followed by `:` or a space and not
# preceded by a word character or `:`, so test names like `skipped_and_invalid_path` do not count.
count_skips() {
  awk '{ line = tolower($0); n += gsub(/(^|[^a-z0-9_:])skipped[: ]/, "", line) } END { print n + 0 }' "$1"
}

# ---- steps ---------------------------------------------------------------------------------

step_prereqs() {
  local missing=0 tool
  need() {
    if ! command -v "$1" >/dev/null 2>&1; then
      echo "  missing: $1 ($2)" >&2
      missing=1
    fi
  }
  need timeout "GNU coreutils"
  need cargo "Rust toolchain"
  need rustc "Rust toolchain"
  need cc "C compiler for Rust build scripts"
  need pkg-config "native/cuju-wayland/build.rs"
  need wayland-scanner "native/cuju-wayland/build.rs (Debian/Ubuntu: libwayland-bin)"
  need node "Node >= 20 for web tests"
  need npm "web tests"
  need clang "clang with the wasm32 target, for web and cuju-cli tests"
  need wasm-ld "exact name on PATH, for web tests (Debian/Ubuntu: lld)"
  if [ "$require_dbus" = 1 ]; then need dbus-daemon "D-Bus restart tests (Debian/Ubuntu: dbus-daemon or dbus)"; fi
  [ "$missing" -eq 0 ] || die "missing prerequisites"

  # The driver already resolved clever and checked its version; this shows what every step runs.
  note "clever: $CLEVER ($("$CLEVER" --version)); bare \`clever\` on PATH: $(type -P clever)"
  cargo clippy --version >/dev/null 2>&1 || die "cargo clippy is not installed (rustup component add clippy)"
  note "$(rustc --version); $(cargo --version); $(cargo clippy --version)"

  local node_major
  node_major=$(node -p 'process.versions.node.split(".")[0]')
  [ "$node_major" -ge 20 ] || die "node >= 20 required (found $(node --version))"
  note "node $(node --version)"

  for tool in wayland-client wayland-cursor wayland-protocols xkbcommon; do
    pkg-config --exists "$tool" || die "pkg-config cannot find $tool development files"
  done
  note "pkg-config: wayland-client $(pkg-config --modversion wayland-client), wayland-protocols $(pkg-config --modversion wayland-protocols), xkbcommon $(pkg-config --modversion xkbcommon)"

  # The target, ABI and link flags web/tests/wasm_integration.test.mjs and cuju-cli's web build
  # use; returning a struct exercises the experimental multivalue ABI.
  local probe_dir
  probe_dir=$(mktemp -d "$log_dir/wasm-probe.XXXXXX")
  printf '%s\n' 'typedef struct { int low; int high; } cuju_pair;' \
    'cuju_pair cuju_probe(int value) { cuju_pair pair = { value, value + 1 }; return pair; }' \
    >"$probe_dir/probe.c"
  clang --target=wasm32 -mcpu=mvp -mmultivalue -Xclang -target-abi -Xclang experimental-mv \
    -std=c11 -ffreestanding -nostdlib -O2 -c -x c "$probe_dir/probe.c" -o "$probe_dir/probe.o" \
    || die "clang cannot compile for wasm32 with the multivalue ABI"
  wasm-ld --no-entry --stack-first -z stack-size=262144 --initial-heap=65536 \
    --export=__heap_base --export=__data_end --export=cuju_probe \
    "$probe_dir/probe.o" -o "$probe_dir/probe.wasm" \
    || die "wasm-ld cannot link a wasm32 object with the web build's flags"
  rm -rf -- "${probe_dir:?}"
  note "$(clang --version | head -n 1); wasm-ld $(wasm-ld --version | head -n 1)"

  # Shared libraries loaded at run time: the Vulkan loader (ash dlopens libvulkan.so.1) and
  # fontconfig (system font discovery), plus at least one Vulkan driver manifest.
  have_shared_library libvulkan.so.1 || die "Vulkan loader libvulkan.so.1 not found (Debian/Ubuntu: libvulkan1)"
  have_shared_library libfontconfig.so.1 || die "libfontconfig.so.1 not found (Debian/Ubuntu: libfontconfig1)"
  local driver_found=0 directory
  if [ -n "${VK_DRIVER_FILES:-}${VK_ICD_FILENAMES:-}" ]; then driver_found=1; fi
  for directory in /usr/share/vulkan/icd.d /etc/vulkan/icd.d /usr/local/share/vulkan/icd.d; do
    if compgen -G "$directory/*.json" >/dev/null; then driver_found=1; fi
  done
  [ "$driver_found" -eq 1 ] || die "no Vulkan driver manifest (Debian/Ubuntu: mesa-vulkan-drivers for lavapipe)"

  if command -v dbus-daemon >/dev/null 2>&1; then
    note "dbus-daemon: $(command -v dbus-daemon)"
  else
    note "dbus-daemon not installed: the 4 D-Bus restart tests will skip"
  fi
  if [ "$strict" = 1 ]; then
    : "${WAYLAND_DISPLAY:?CUJU_VERIFY_STRICT=1 needs an active Wayland session (WAYLAND_DISPLAY)}"
    note "strict mode (P7, zero skips): WAYLAND_DISPLAY=$WAYLAND_DISPLAY; the test step also needs VK_EXT_headless_surface and clever-hot-reload (CUJU_HOT_RELOAD_BIN, sibling ../clever-hot-reload/build/clever-hot-reload, or PATH)"
  else
    note "non-strict: Wayland, headless-surface and hot reload skips are counted and reported, not enforced"
  fi
  if [ "$require_dbus" = 1 ]; then note "D-Bus restart tests must run (CUJU_VERIFY_REQUIRE_DBUS=1)"; fi
}

step_fmt() {
  local timeout_seconds count
  timeout_seconds=$(step_timeout fmt 600)
  count=$(list_files clvr . | tr -cd '\0' | wc -c)
  [ "$count" -gt 0 ] || die "no .clvr files found"
  note "clever fmt --check on $count files"
  list_files clvr . | xargs -0 timeout "$timeout_seconds" "$CLEVER" fmt --check
}

step_check() {
  local timeout_seconds count failures
  timeout_seconds=$(step_timeout check 900)
  count=$(list_files clvr "${CHECK_ROOTS[@]}" | tr -cd '\0' | wc -c)
  [ "$count" -gt 0 ] || die "no .clvr files found under ${CHECK_ROOTS[*]}"
  note "clever check on $count files under ${CHECK_ROOTS[*]} (jobs=$jobs, timeout=${timeout_seconds}s each)"
  local check_logs="$log_dir/check"
  rm -rf -- "${check_logs:?}"
  mkdir -p -- "$check_logs"
  # Each worker prints nothing on success, and the file name plus its output on failure, and
  # leaves a .failed marker. xargs exits 123 when any worker fails, which fails the step.
  # shellcheck disable=SC2016  # the worker body expands its own variables
  list_files clvr "${CHECK_ROOTS[@]}" \
    | CHECK_LOGS=$check_logs CHECK_TIMEOUT=$timeout_seconds xargs -0 -n 1 -P "$jobs" bash -c '
        log="$CHECK_LOGS/$(printf "%s" "$1" | tr "/" "_").log"
        if timeout --kill-after=30 "$CHECK_TIMEOUT" "$CLEVER" check "$1" >"$log" 2>&1; then
          exit 0
        else
          status=$?
          touch "$log.failed"
          { echo "FAIL (exit $status): clever check $1"; sed "s/^/    /" "$log"; } >&2
          exit 1
        fi' _ \
    || {
      failures=$(find "$check_logs" -name '*.failed' | wc -l)
      die "clever check failed ($failures of $count files; logs in $check_logs)"
    }
  note "clever check: $count files ok"
}

step_smoke() {
  CUJU_SMOKE_LOG_DIR="$log_dir/smoke" scripts/smoke.sh
}

step_deps() {
  local timeout_seconds manifest tree
  timeout_seconds=$(step_timeout deps 600)
  for manifest in "$WORKSPACE_MANIFEST" "$BRIDGE_MANIFEST"; do
    tree="$log_dir/tree-$(basename "$(dirname "$manifest")").txt"
    # Saved first, so a cargo failure cannot read as "no matches".
    timeout "$timeout_seconds" cargo tree --locked --manifest-path "$manifest" --workspace \
      -e normal --target all --prefix none >"$tree"
    [ -s "$tree" ] || die "empty dependency tree for $manifest"
    awk -v pattern="^($PROHIBITED_DEPENDENCIES)" '
      { name = tolower($1) }
      name ~ pattern { print "prohibited dependency: " $0; bad = 1 }
      END { exit bad }' "$tree" \
      || die "prohibited normal dependency in $manifest"
    note "dependency guard ok: $manifest ($(sort -u "$tree" | wc -l) packages)"
  done
}

step_clippy() {
  local timeout_seconds
  timeout_seconds=$(step_timeout clippy 2700)
  timeout "$timeout_seconds" cargo clippy --locked --manifest-path "$WORKSPACE_MANIFEST" \
    --workspace --all-targets -- -D warnings
}

step_bridge() {
  local timeout_seconds
  timeout_seconds=$(step_timeout bridge 900)
  timeout "$timeout_seconds" cargo test --locked --manifest-path "$BRIDGE_MANIFEST"
}

step_test() {
  local timeout_seconds test_log skips dbus_skips hot_reload_skips
  timeout_seconds=$(step_timeout test 3600)
  test_log="$log_dir/test.log"
  if [ "$strict" = 1 ]; then
    # Full P7: a missing Wayland session, VK_EXT_headless_surface or clever-hot-reload fails the
    # test that needs it instead of printing a skip notice.
    export CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1 CUJU_REQUIRE_HOT_RELOAD=1
    note "strict: CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1 CUJU_REQUIRE_HOT_RELOAD=1"
  fi
  # --nocapture so the D-Bus skip notice (eprintln!, hidden by libtest for passing tests) is counted.
  timeout "$timeout_seconds" cargo test --locked --manifest-path "$WORKSPACE_MANIFEST" \
    --workspace --no-fail-fast -- --nocapture 2>&1 | tee "$test_log"
  skips=$(count_skips "$test_log")
  dbus_skips=$(grep -ci 'skipped: dbus-daemon' "$test_log" || true)
  hot_reload_skips=$(grep -ci 'clever-hot-reload not found' "$test_log" || true)
  note "skip notices: $skips (D-Bus: $dbus_skips; hot reload: $hot_reload_skips)"
  grep -i -E '(^|[^a-z0-9_:])skipped[: ]' "$test_log" | sed 's/^/    /' | head -n 40 || true
  if [ "$strict" = 1 ] && [ "$skips" -ne 0 ]; then
    die "strict mode requires zero skip notices (Wayland, Vulkan headless surface, hot reload and D-Bus)"
  fi
  if [ "$require_dbus" = 1 ] && [ "$dbus_skips" -ne 0 ]; then
    die "CUJU_VERIFY_REQUIRE_DBUS=1 but the D-Bus restart tests skipped"
  fi
}

step_web() {
  local timeout_seconds
  timeout_seconds=$(step_timeout web 900)
  timeout "$timeout_seconds" npm --prefix web test
}

step_ignored() {
  local timeout_seconds
  timeout_seconds=$(step_timeout ignored 1800)
  timeout "$timeout_seconds" cargo test --locked --manifest-path "$WORKSPACE_MANIFEST" \
    -p cuju-runner -- --ignored
}

# ---- driver --------------------------------------------------------------------------------

if [ "${1:-}" = "--list" ]; then
  echo "core: ${CORE_STEPS[*]}"
  echo "opt-in: ${OPT_IN_STEPS[*]}"
  exit 0
fi

steps=("$@")
if [ "${#steps[@]}" -eq 0 ]; then steps=("${CORE_STEPS[@]}"); fi
needs_clever=0
for step in "${steps[@]}"; do
  case " ${CORE_STEPS[*]} ${OPT_IN_STEPS[*]} " in
    *" $step "*) ;;
    *) die "unknown step '$step' (scripts/verify.sh --list)" ;;
  esac
  if [ "$step" != deps ]; then needs_clever=1; fi
done

for variable in CLEVER_TOOLCHAIN CLEVER_TOOLCHAIN_VERSION CLEVER_STD; do
  if [ -n "${!variable+set}" ]; then
    note "ignoring $variable=${!variable} (the pin in clever-toolchain applies)"
    unset "$variable"
  fi
done

# Absolute (relative values are taken from the calling directory): $log_dir/bin goes on PATH and
# must stay valid in every directory a step or test runs in. When CUJU_VERIFY_LOG_DIR is provided,
# always create a unique script-owned subdirectory beneath it so pre-existing files in the supplied
# directory are never modified or deleted.
keep_logs=1
if [ -n "${CUJU_VERIFY_LOG_DIR:-}" ]; then
  base_log_dir=$(cd -- "$caller_dir" && mkdir -p -- "$CUJU_VERIFY_LOG_DIR" && cd -- "$CUJU_VERIFY_LOG_DIR" && pwd -P) \
    || die "cannot create CUJU_VERIFY_LOG_DIR '$CUJU_VERIFY_LOG_DIR'"
  log_dir=$(mktemp -d -- "$base_log_dir/verify-run.XXXXXX") \
    || die "cannot create run log directory under '$base_log_dir'"
else
  log_dir=$(cd -- "$caller_dir" && temporary=$(mktemp -d "${TMPDIR:-/tmp}/cuju-verify.XXXXXX") && cd -- "$temporary" && pwd -P) \
    || die "cannot create a temporary log directory under '${TMPDIR:-/tmp}'"
  keep_logs=0
fi

if [ "$needs_clever" = 1 ]; then
  CLEVER=$(cd -- "$caller_dir" && "$repo_root/scripts/smoke.sh" --resolve-clever) \
    || die "no usable clever (see \"Which clever runs\" in scripts/smoke.sh)"
  mkdir -p -- "$log_dir/bin"
  ln -sfn -- "$CLEVER" "$log_dir/bin/clever"
  CUJU_CLEVER_BIN=$CLEVER
  PATH="$log_dir/bin:$PATH"
  export CLEVER CUJU_CLEVER_BIN PATH
  note "clever: $CLEVER (also CUJU_CLEVER_BIN, and \`clever\` on PATH via $log_dir/bin)"
fi

note "steps: ${steps[*]}; logs in $log_dir"
for step in "${steps[@]}"; do
  echo
  echo "==> $step"
  started=$(date +%s)
  # A subshell per step: a failure anywhere inside (set -e, pipefail, die) ends that step, and
  # the driver stops at it. The subshell must not sit in an `if`/`||` context, where bash
  # would disable errexit inside it, so its status is read with errexit off in the parent.
  set +e
  ( set -e; "step_$step" )
  status=$?
  set -e
  if [ "$status" -ne 0 ]; then
    echo "verify: step '$step' FAILED (exit $status) after $(( $(date +%s) - started ))s (logs in $log_dir)" >&2
    exit 1
  fi
  echo "<== $step ok ($(( $(date +%s) - started ))s)"
done

echo
note "all steps passed: ${steps[*]}"
if [ "$keep_logs" -eq 0 ]; then rm -rf -- "$log_dir"; fi
