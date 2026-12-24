"""Build the CodeMode loadout preview against a local pi-rust SDK."""
import argparse
import json
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('native', type=Path)
parser.add_argument('output', type=Path)
args = parser.parse_args()
here = Path(__file__).resolve().parent
sdk = (args.native / 'crates/rpi-plugin-sdk').resolve(strict=True)
if 'pub fn register_prepare_loadout(' not in (sdk / 'src/lib.rs').read_text(encoding='utf-8'):
    parser.error('the native checkout must support register_prepare_loadout')
output = args.output.resolve()
output.mkdir(parents=True, exist_ok=False)
version = next(line for line in (here / 'Cargo.toml').read_text().splitlines() if line.startswith('version ='))
(output / 'Cargo.toml').write_text(f'''[workspace]
[package]
name = "rpi-codemode"
{version}
edition = "2021"
build = {json.dumps(str(here / 'build.rs'))}
[lib]
path = {json.dumps(str(here / 'src/lib.rs'))}
crate-type = ["cdylib"]
[dependencies]
rpi-plugin-sdk = {{ path = {json.dumps(str(sdk))}, features = ["quickjs-allocator"] }}
rquickjs = {{ version = "=0.8.1", default-features = false, features = ["allocator"] }}
serde_json = "1"
''', encoding='utf-8')
subprocess.run(['cargo', 'rustc', '--lib', '--target-dir', 'target', '--', '--cfg', 'rpi_loadout'], cwd=output, check=True)
