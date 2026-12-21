"""Build Todo and Run Stats against a local event-capable SDK in a new directory."""
import argparse
import json
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('native', type=Path)
parser.add_argument('output', type=Path)
parser.add_argument('--services', action='store_true', help='also build the Workflow to Todo service preview')
parser.add_argument('--commands', action='store_true', help='enable dynamic Todo commands')
args = parser.parse_args()
sdk = (args.native / 'crates/rpi-plugin-sdk').resolve(strict=True)
if not (sdk / 'src/plugin_events.rs').is_file():
    parser.error('expected a pi-rust checkout with native plugin events')
packages = Path(__file__).resolve().parents[1] / 'packages'
root = args.output.resolve()
root.mkdir(parents=True, exist_ok=False)
names = ['rpi-todo', 'rpi-run-stats']
flags = ['--check-cfg', 'cfg(rpi_plugin_events)', '--cfg', 'rpi_plugin_events',
         '--check-cfg', 'cfg(rpi_plugin_services)', '--check-cfg', 'cfg(rpi_live_commands)']
if args.commands:
    if not (sdk / 'src/live_commands.rs').is_file():
        parser.error('expected a pi-rust checkout with live commands')
    flags.extend(['--cfg', 'rpi_live_commands'])
if args.services:
    if not (sdk / 'src/plugin_services.rs').is_file():
        parser.error('expected a pi-rust checkout with native plugin services')
    names.append('rpi-workflow')
    flags.extend(['--cfg', 'rpi_plugin_services'])
for name in names:
    package = packages / name
    target = root / name
    target.mkdir()
    version = next(line for line in (package / 'Cargo.toml').read_text().splitlines() if line.startswith('version ='))
    extra = ''
    if name == 'rpi-workflow':
        extra = '''fs2 = "0.4"
serde = { version = "1", features = ["derive"] }
sha2 = "0.10"
tempfile = "3"
uuid = { version = "1", features = ["v4"] }
'''
    (target / 'Cargo.toml').write_text(f'''[workspace]
[package]
name = "{name}"
{version}
edition = "2021"
[lib]
path = {json.dumps(str(package / 'src/lib.rs'))}
crate-type = ["cdylib"]
[dependencies]
rpi-plugin-sdk = {{ path = {json.dumps(str(sdk))} }}
serde_json = "1"
{extra}
''', encoding='utf-8')
    subprocess.run(['cargo', 'rustc', '--lib', '--target-dir', str(root / 'target'), '--',
                    *flags], cwd=target, check=True)
