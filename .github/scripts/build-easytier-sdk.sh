#!/usr/bin/env bash
# Build the desktop EasyTier FFI in its own upstream dependency workspace.
set -euo pipefail

revision=8428a89d2dabc94c97d370ec607c6ca142473626
output=${1:?Pass an output directory}
script_dir=$(dirname "$0")
mkdir -p "$output"
build_dir=$(mktemp -d "${TMPDIR:-/tmp}/rpi-easytier-sdk.XXXXXX")
trap 'rm -rf -- "$build_dir"' EXIT
source_dir="$build_dir/source"
mkdir "$source_dir"
curl -fsSL --retry 3 --connect-timeout 15 --max-time 180 \
  "https://api.github.com/repos/EasyTier/EasyTier/tarball/$revision" \
  -o "$build_dir/source.tar.gz"
tar -xzf "$build_dir/source.tar.gz" --strip-components=1 -C "$source_dir"

windows_patch=
case "$(uname -s)" in
  Darwin) library=libeasytier_ffi.dylib ;;
  Linux) library=libeasytier_ffi.so ;;
  MINGW*|MSYS*|CYGWIN*)
    library=easytier_ffi.dll
    windows_patch="$script_dir/easytier-windows-userspace.patch"
    # Neither FakeTCP nor the pnet fallback is needed for userspace TCP/UDP.
    # Git for Windows may check out the patch with CRLF line endings.
    tr -d '\r' < "$windows_patch" | git -C "$source_dir" apply --unidiff-zero
    ;;
  *) echo 'Unsupported EasyTier SDK build host' >&2; exit 1 ;;
esac

# The extension workspace's warnings policy does not apply to upstream code.
unset RUSTFLAGS
export CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
cargo +stable build --locked --release --manifest-path "$source_dir/Cargo.toml" \
  --target-dir "$build_dir/target" -p easytier-ffi >&2
if [ -n "$windows_patch" ]; then
  # Fail here rather than publishing an SDK with an unresolved DLL import.
  python -c 'import ctypes, pathlib, sys; ctypes.CDLL(str(pathlib.Path(sys.argv[1]).resolve()))' \
    "$build_dir/target/release/$library"
fi
cp "$build_dir/target/release/$library" "$output/$library"
{
  printf 'EasyTier v2.6.4 is bundled under the GNU LGPL version 3.\n'
  printf 'Corresponding source and build files: https://github.com/EasyTier/EasyTier/tree/%s\n\n' "$revision"
  cat "$source_dir/LICENSE"
  printf '\n\n'
  cat "$script_dir/GPL-3.0-only.txt"
  if [ -n "$windows_patch" ]; then
    printf '\n\nWindows userspace build patch follows.\n\n'
    cat "$windows_patch"
  fi
} > "$output/LICENSE-EasyTier"
python -c 'import pathlib, sys; print(pathlib.Path(sys.argv[1]).resolve().as_posix())' "$output/$library"
