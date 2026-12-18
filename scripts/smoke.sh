#!/usr/bin/env bash
# Run every Clever smoke entry point and require each one to exit 0 AND print exactly `1`
# (optionally followed by one newline).
#
#   scripts/smoke.sh                   # run all smokes
#   scripts/smoke.sh --list            # print the smoke table (file and entry function)
#   scripts/smoke.sh NAME...           # run only the named entries (a function name, or a file
#                                      # path for every entry in that file)
#   scripts/smoke.sh --resolve-clever  # print the clever every Cuju script runs (see below)
#
# Environment:
#   CUJU_SMOKE_JOBS     parallel smokes (default: min(nproc, 4); each process can use 1-3 GB)
#   CUJU_SMOKE_TIMEOUT  per-smoke timeout in seconds (default: 900)
#   CUJU_SMOKE_LOG_DIR  keep logs in a unique `smoke-run.XXXXXX` subdirectory here (relative to
#                       the calling directory; pre-existing files are never modified or deleted;
#                       default: a temporary directory under TMPDIR, itself relative to the
#                       calling directory, removed on success)
#   CLEVER, CUJU_CLEVER_BIN   which clever to run (see below)
#
# Which clever runs (this script and scripts/verify.sh), resolved once:
#   1. CLEVER, else 2. CUJU_CLEVER_BIN (what the Rust crates read), else 3. `clever` on PATH.
#   A value containing `/` is a path relative to the calling directory; a bare name (and the
#   default) is looked up on PATH from the calling directory; an empty value counts as unset.
#   Each candidate is then resolved against the repository root, into the toolchain binary that
#   actually runs:
#   - The clever toolchain shim (~/.clever/bin/clever) picks a toolchain from the directory it
#     runs in (./clever-toolchain, else its default), so a later run from a temporary directory,
#     such as a Cargo test package in /tmp, could silently use another version. It is detected
#     by a successful `toolchain show` run from the repository root, whose second line names the
#     toolchain directory the pin selects; DIR/bin/clever is used instead, and must itself
#     reject `toolchain show` (no shim behind a shim). A shim reporting the pinned toolchain as
#     not installed fails the run.
#   - A toolchain binary (a release's bin/clever or a compiler build) rejects `toolchain show`
#     and is used as it is.
#   The result is a canonical absolute path (symlinks resolved). If CLEVER and CUJU_CLEVER_BIN
#   are both set they must resolve to the same file, otherwise the run fails. Its `--version`,
#   run from / and from the repository root, must match ./clever-toolchain. CLEVER_TOOLCHAIN,
#   CLEVER_TOOLCHAIN_VERSION and CLEVER_STD are cleared first, so an ambient override cannot make
#   the checked toolchain differ from the one the smokes (or later steps) run.
#
# The table below is the single list of smokes. Every tests/*.clvr file must appear in it.
# A new, unmapped file fails the run until it is added here, so no smoke is silently skipped.
# There is no allowlist: any result other than `1` fails.
set -euo pipefail

caller_dir=$PWD
repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)

for variable in CLEVER_TOOLCHAIN CLEVER_TOOLCHAIN_VERSION CLEVER_STD; do
  if [ -n "${!variable+set}" ]; then
    echo "smoke: ignoring $variable=${!variable} (the pin in clever-toolchain applies)" >&2
    unset "$variable"
  fi
done

# Prints the canonical absolute path of the executable named by $2 (from variable $1), looked
# up from the calling directory.
lookup_clever() {
  local found=$2
  if [[ $found != */* ]]; then
    found=$(cd -- "$caller_dir" && type -P -- "$found") \
      || { echo "smoke: $1 '$2' not found on PATH" >&2; return 1; }
  elif [[ $found != /* ]]; then
    found=$caller_dir/$found
  fi
  if [ ! -f "$found" ] || [ ! -x "$found" ]; then
    echo "smoke: $1 '$2' is not an executable file" >&2
    return 1
  fi
  realpath -e -- "$found"
}

# Prints the toolchain binary the canonical executable $2 (from variable $1) runs from the
# repository root: the toolchain the clever shim selects there, or $2 itself (see above).
unwrap_clever() {
  local label=$1 candidate=$2 output lines directory target
  if ! output=$(cd -- "$repo_root" && timeout 60 "$candidate" toolchain show 2>/dev/null </dev/null); then
    if [[ ${output%%$'\n'*} == *"not installed"* ]]; then
      echo "smoke: $label is the clever toolchain shim ($candidate); for $repo_root it says: ${output%%$'\n'*}" >&2
      return 1
    fi
    echo "$candidate"
    return 0
  fi
  lines=$(printf '%s\n' "$output" | wc -l)
  directory=${output#*$'\n'}
  if [ "$lines" -ne 2 ] || [[ ${output%%$'\n'*} != [0-9]*" ("*")" ]] || [[ $directory != /* ]]; then
    echo "smoke: $label ($candidate): unexpected 'toolchain show' output from $repo_root:" >&2
    printf '%s\n' "$output" | sed 's/^/    /' >&2
    return 1
  fi
  target=$directory/bin/clever
  if [ ! -f "$target" ] || [ ! -x "$target" ]; then
    echo "smoke: $label ($candidate) selects $directory, which has no executable bin/clever" >&2
    return 1
  fi
  target=$(realpath -e -- "$target") || return 1
  if (cd -- "$repo_root" && timeout 60 "$target" toolchain show) >/dev/null 2>&1 </dev/null; then
    echo "smoke: $label ($candidate) selects $target, which is itself a toolchain shim" >&2
    return 1
  fi
  echo "smoke: $label ($candidate) is the clever toolchain shim; using the toolchain it selects for this repository: $target" >&2
  echo "$target"
}

# Prints the clever to run, following the precedence above, after checking its version.
resolve_clever() {
  local from_clever="" from_bin="" chosen wanted_version actual_version directory
  command -v timeout >/dev/null || { echo "smoke: GNU timeout not found" >&2; return 1; }
  if [ -n "${CLEVER:-}" ]; then
    from_clever=$(lookup_clever CLEVER "$CLEVER") || return 1
    from_clever=$(unwrap_clever CLEVER "$from_clever") || return 1
  fi
  if [ -n "${CUJU_CLEVER_BIN:-}" ]; then
    from_bin=$(lookup_clever CUJU_CLEVER_BIN "$CUJU_CLEVER_BIN") || return 1
    from_bin=$(unwrap_clever CUJU_CLEVER_BIN "$from_bin") || return 1
  fi
  if [ -n "$from_clever" ] && [ -n "$from_bin" ] && [ "$from_clever" != "$from_bin" ]; then
    echo "smoke: CLEVER ($CLEVER) runs $from_clever but CUJU_CLEVER_BIN ($CUJU_CLEVER_BIN) runs $from_bin; unset one" >&2
    return 1
  fi
  chosen=${from_clever:-$from_bin}
  if [ -z "$chosen" ]; then
    chosen=$(lookup_clever "clever on PATH" clever) \
      || { echo "smoke: set CLEVER or CUJU_CLEVER_BIN, or put the pinned clever on PATH" >&2; return 1; }
    chosen=$(unwrap_clever "clever on PATH" "$chosen") || return 1
  fi
  wanted_version=$(sed -e 's/#.*//' -e 's/[[:space:]]//g' "$repo_root/clever-toolchain" | grep -v '^$' | head -n 1)
  [ -n "$wanted_version" ] || { echo "smoke: $repo_root/clever-toolchain names no version" >&2; return 1; }
  # From / (no clever-toolchain applies) and from the repository root: the same answer is needed
  # wherever a later step runs it.
  for directory in / "$repo_root"; do
    actual_version=$(cd -- "$directory" && timeout 60 "$chosen" --version </dev/null) \
      || { echo "smoke: '$chosen --version' failed in $directory" >&2; return 1; }
    case "$actual_version" in
      "clever $wanted_version "* | "clever $wanted_version") ;;
      *)
        echo "smoke: clever-toolchain pins $wanted_version but '$chosen --version' in $directory says: $actual_version" >&2
        return 1
        ;;
    esac
  done
  if [ "$(head -c 2 -- "$chosen")" = '#!' ]; then
    echo "smoke: warning: $chosen is a script; if it picks a toolchain by directory, runs elsewhere may differ" >&2
  fi
  echo "$chosen"
}

# Whether file $1 holds exactly `1`, optionally followed by one newline.
prints_one() {
  printf '1' | cmp -s - "$1" || printf '1\n' | cmp -s - "$1"
}

# Worker mode (started by the pool below, with CLEVER already resolved and exported): run one
# smoke and write its verdict. Always exits 0 so xargs keeps going; the parent decides pass/fail
# from the verdict files and fails if one is missing.
if [ "${1:-}" = "--run-one" ]; then
  file=$2 function_name=$3 log_dir=${CUJU_SMOKE_WORKER_LOG_DIR:?} timeout_seconds=${CUJU_SMOKE_TIMEOUT:?}
  cd -- "$repo_root"
  stdout_log="$log_dir/$function_name.out"
  stderr_log="$log_dir/$function_name.err"
  rm -f -- "${log_dir:?}/$function_name.result"
  started=$(date +%s)
  set +e
  timeout --kill-after=30 "$timeout_seconds" "${CLEVER:?}" run "$file" "$function_name" \
    >"$stdout_log" 2>"$stderr_log" </dev/null
  status=$?
  set -e
  elapsed=$(( $(date +%s) - started ))
  if [ "$status" -eq 0 ] && prints_one "$stdout_log"; then
    verdict="PASS"
  elif [ "$status" -eq 124 ] || [ "$status" -eq 137 ]; then
    verdict="FAIL (timeout after ${timeout_seconds}s)"
  elif [ "$status" -ne 0 ]; then
    verdict="FAIL (exit $status)"
  else
    verdict="FAIL (printed '$(head -c 200 -- "$stdout_log" | tr '\n' '|')', expected '1')"
  fi
  printf '%s %s %ss %s\n' "$function_name" "$file" "$elapsed" "$verdict" >"$log_dir/$function_name.result"
  echo "$verdict  $function_name ($file, ${elapsed}s)"
  exit 0
fi

if [ "${1:-}" = "--resolve-clever" ]; then
  [ "$#" -eq 1 ] || { echo "smoke: --resolve-clever takes no arguments" >&2; exit 2; }
  resolve_clever
  exit
fi

cd -- "$repo_root"

SMOKES=(
  "tests/a11y_actions_smoke.clvr a11yActionsSmoke"
  "tests/a11y_focus_smoke.clvr a11yFocusSmoke"
  "tests/a11y_names_smoke.clvr a11yNamesSmoke"
  "tests/collection_type_ahead_smoke.clvr collectionTypeAheadSmoke"
  "tests/desktop_services_smoke.clvr desktopServicesSmoke"
  "tests/drag_drop_memo_smoke.clvr dragDropMemoSmoke"
  "tests/drag_drop_nested_smoke.clvr dragDropNestedSmoke"
  "tests/drag_drop_smoke.clvr dragDropSmoke"
  "tests/grid_view_smoke.clvr gridViewSmoke"
  "tests/hierarchy_list_smoke.clvr hierarchyListSmoke"
  "tests/lazy_list_smoke.clvr lazyListSmoke"
  "tests/memo_deps_smoke.clvr memoDepsSmoke"
  "tests/primitives_extra_smoke.clvr uiSmokePrimitivesExtra"
  "tests/rich_text_smoke.clvr richTextSmoke"
  "tests/selection_area_smoke.clvr selectionAreaSmoke"
  "tests/text_area_smoke.clvr textAreaSmoke"
  "tests/text_field_placeholder_smoke.clvr textFieldPlaceholderSmoke"
  "tests/text_input_mouse_smoke.clvr textInputMouseSmoke"
  "tests/text_parity_smoke.clvr textParitySmoke"
  "examples/gallery/src/gallery_smoke.clvr gallerySmoke"
)

timeout_seconds=${CUJU_SMOKE_TIMEOUT:-900}
default_jobs=$(nproc 2>/dev/null || echo 1)
if [ "$default_jobs" -gt 4 ]; then default_jobs=4; fi
jobs=${CUJU_SMOKE_JOBS:-$default_jobs}

die() { echo "smoke: $*" >&2; exit 2; }

# A leading zero is refused too: `xargs -P 00` means unlimited and `timeout 00` means none.
case "$jobs" in '' | *[!0-9]* | 0*) die "CUJU_SMOKE_JOBS must be a positive integer (got '$jobs')" ;; esac
case "$timeout_seconds" in '' | *[!0-9]* | 0*) die "CUJU_SMOKE_TIMEOUT must be a positive integer (got '$timeout_seconds')" ;; esac

# Fail closed: every tests/*.clvr file is mapped, and every mapped file exists.
declare -A mapped_files=()
declare -A seen_functions=()
for entry in "${SMOKES[@]}"; do
  read -r file function_name <<<"$entry"
  [ -f "$file" ] || die "mapped smoke file is missing: $file"
  grep -qF "fun $function_name(" "$file" || die "entry $function_name not found in $file"
  [ -z "${seen_functions[$function_name]:-}" ] || die "duplicate smoke entry name: $function_name"
  seen_functions[$function_name]=1
  mapped_files[$file]=1
done
unmapped=0
shopt -s nullglob
for file in tests/*.clvr; do
  if [ -z "${mapped_files[$file]:-}" ]; then
    echo "smoke: unmapped smoke input $file: add it to SMOKES in scripts/smoke.sh" >&2
    unmapped=1
  fi
done
shopt -u nullglob
# Every non-private top-level `fun ...Smoke...(` in a mapped file is an entry point and must be
# mapped too, so a second smoke added to an existing file is not silently skipped.
for file in "${!mapped_files[@]}"; do
  while IFS= read -r function_name; do
    if [ -z "${seen_functions[$function_name]:-}" ]; then
      echo "smoke: unmapped smoke entry $function_name in $file: add it to SMOKES in scripts/smoke.sh" >&2
      unmapped=1
    fi
  done < <(grep -oE '^(export[[:space:]]+)?fun[[:space:]]+[A-Za-z0-9_]*Smoke[A-Za-z0-9_]*\(' "$file" \
    | sed -E 's/^(export[[:space:]]+)?fun[[:space:]]+//; s/\($//')
done
[ "$unmapped" -eq 0 ] || exit 2

if [ "${1:-}" = "--list" ]; then
  printf '%s\n' "${SMOKES[@]}"
  exit 0
fi

# A file path selects every entry in that file; an entry named twice runs once.
selected=()
if [ "$#" -eq 0 ]; then
  selected=("${SMOKES[@]}")
else
  declare -A selected_functions=()
  for wanted in "$@"; do
    matched=0
    for entry in "${SMOKES[@]}"; do
      read -r file function_name <<<"$entry"
      if [ "$wanted" = "$function_name" ] || [ "$wanted" = "$file" ]; then
        matched=1
        if [ -z "${selected_functions[$function_name]:-}" ]; then
          selected_functions[$function_name]=1
          selected+=("$entry")
        fi
      fi
    done
    [ "$matched" -eq 1 ] || die "unknown smoke '$wanted' (see scripts/smoke.sh --list)"
  done
fi

command -v timeout >/dev/null || die "GNU timeout not found"
CLEVER=$(resolve_clever) || die "no usable clever (see the CLEVER notes in scripts/smoke.sh)"

# The log directory is absolute (relative values are taken from the calling directory), so the
# workers and the messages below name the same place. When CUJU_SMOKE_LOG_DIR is provided, always
# create a unique script-owned subdirectory beneath it so pre-existing files in the supplied
# directory are never modified or deleted.
keep_logs=1
if [ -n "${CUJU_SMOKE_LOG_DIR:-}" ]; then
  base_log_dir=$(cd -- "$caller_dir" && mkdir -p -- "$CUJU_SMOKE_LOG_DIR" && cd -- "$CUJU_SMOKE_LOG_DIR" && pwd -P) \
    || die "cannot create CUJU_SMOKE_LOG_DIR '$CUJU_SMOKE_LOG_DIR'"
  log_dir=$(mktemp -d -- "$base_log_dir/smoke-run.XXXXXX") \
    || die "cannot create run log directory under '$base_log_dir'"
else
  log_dir=$(cd -- "$caller_dir" && temporary=$(mktemp -d "${TMPDIR:-/tmp}/cuju-smoke.XXXXXX") && cd -- "$temporary" && pwd -P) \
    || die "cannot create a temporary log directory under '${TMPDIR:-/tmp}'"
  keep_logs=0
fi
echo "smoke: ${#selected[@]} entries, jobs=$jobs, timeout=${timeout_seconds}s, clever=$CLEVER, logs in $log_dir"

export CUJU_SMOKE_WORKER_LOG_DIR=$log_dir CUJU_SMOKE_TIMEOUT=$timeout_seconds CLEVER
printf '%s\n' "${selected[@]}" \
  | xargs -P "$jobs" -L 1 bash "$repo_root/scripts/smoke.sh" --run-one \
  || die "smoke worker pool failed (xargs exit $?)"
failed=0
echo
echo "smoke summary:"
for entry in "${selected[@]}"; do
  read -r file function_name <<<"$entry"
  result="$log_dir/$function_name.result"
  if [ ! -f "$result" ]; then
    echo "  FAIL (no result)  $function_name ($file)"
    failed=$((failed + 1))
    continue
  fi
  read -r _ _ elapsed verdict <"$result"
  printf '  %-6s %-28s %6s  %s\n' "${verdict%% *}" "$function_name" "$elapsed" "$file"
  if [ "$verdict" != "PASS" ]; then
    failed=$((failed + 1))
    echo "    $verdict"
    echo "    --- stdout (last 20 lines) ---"
    tail -n 20 -- "$log_dir/$function_name.out" | sed 's/^/    /'
    echo "    --- stderr (last 20 lines) ---"
    tail -n 20 -- "$log_dir/$function_name.err" | sed 's/^/    /'
  fi
done

if [ "$failed" -ne 0 ]; then
  echo "smoke: $failed of ${#selected[@]} failed (logs kept in $log_dir)" >&2
  exit 1
fi
echo "smoke: all ${#selected[@]} passed"
if [ "$keep_logs" -eq 0 ]; then rm -rf -- "$log_dir"; fi
