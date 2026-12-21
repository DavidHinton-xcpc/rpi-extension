"""Build the adapter against a local pi-rust SDK without changing the workspace lock."""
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
source = (sdk / 'src/lib.rs').read_text(encoding='utf-8')
if 'pub fn replace_live_tools(' not in source:
    parser.error('the native checkout must support replace_live_tools')
output = args.output.resolve()
output.mkdir(parents=True, exist_ok=False)
version = next(line for line in (here / 'Cargo.toml').read_text().splitlines() if line.startswith('version ='))
(output / 'Cargo.toml').write_text(f'''[workspace]
[package]
name = "rpi-mcp-adapter"
{version}
edition = "2021"
build = {json.dumps(str(here / 'build.rs'))}
[lib]
path = {json.dumps(str(here / 'src/lib.rs'))}
crate-type = ["cdylib"]
[dependencies]
rpi-plugin-sdk = {{ path = {json.dumps(str(sdk))} }}
rpi-mcp-core = {{ path = {json.dumps(str(here.parent / 'rpi-mcp-core'))} }}
serde_json = "1"
''', encoding='utf-8')
subprocess.run(['cargo', 'rustc', '--lib', '--target-dir', 'target', '--', '--cfg', 'rpi_live_tools'], cwd=output, check=True)
