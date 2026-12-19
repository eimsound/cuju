#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
staging_dir="$repo_root/docs/site"
output_dir="$repo_root/site"

cleanup() {
  rm -rf -- "$staging_dir"
}
trap cleanup EXIT

cd -- "$repo_root"
rm -rf -- "$staging_dir"

uv run --project docs zensical build -f docs/zensical.toml --clean --strict
uv run --project docs zensical build -f docs/zensical.zh.toml --clean --strict

rm -rf -- "$output_dir"
mv -- "$staging_dir" "$output_dir"
