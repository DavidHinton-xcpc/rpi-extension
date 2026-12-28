"""Validate installed Web UI extension bundles against the manifest contract."""
import argparse
import json
import re
from pathlib import Path

NAME_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
SAFE_SEGMENT = re.compile(r"^[A-Za-z0-9._-]+$")


def validate_manifest(manifest: dict, *, root: Path, name: str) -> list[str]:
    """Validate a manifest against its installed directory.

    `name` is the directory name; manifest `name` may use '-' where the
    sidecar ledger normalized the directory name to '_'.
    """
    errors: list[str] = []
    if not isinstance(manifest, dict):
        return ["manifest must be a JSON object"]
    actual = manifest.get("name")
    if not isinstance(actual, str) or not NAME_RE.fullmatch(actual):
        errors.append("manifest name must be 1..64 ASCII alphanumeric, '-' or '_' characters")
        actual = None
    if actual is not None and actual.replace("-", "_") != name.replace("-", "_"):
        errors.append(f"manifest name {actual!r} does not match extension {name!r}")
    prefix = f"/extensions/{actual}/" if actual else None
    ui = manifest.get("ui") or f"/extensions/{actual or name}/ui.js"
    if not isinstance(ui, str) or not prefix or not ui.startswith(prefix):
        errors.append(f"ui must stay under {prefix or '/extensions/<name>/'}")
    else:
        path_part = ui.split("?", 1)[0].split("#", 1)[0][len(prefix):]
        segments = path_part.split("/")
        if not path_part or not all(
            SAFE_SEGMENT.fullmatch(part) and part not in (".", "..") for part in segments
        ):
            errors.append("ui path contains unsafe segments")
        else:
            target = root.joinpath(*segments)
            if not target.is_file():
                if (root / "ui" / path_part).is_file():
                    target = root / "ui" / path_part
                else:
                    errors.append(f"ui file does not exist: {target}")
            if target.is_symlink():
                errors.append("ui file must not be a symlink")
    for field in ("assetsPrefix", "apiPrefix"):
        value = manifest.get(field)
        if value is not None and (not isinstance(value, str) or not value.startswith("/")):
            errors.append(f"{field} must be an absolute URL path")
    capabilities = manifest.get("capabilities", [])
    if not isinstance(capabilities, list) or not all(isinstance(item, str) for item in capabilities):
        errors.append("capabilities must be a list of strings")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--web-assets-dir",
        type=Path,
        required=True,
        help="Directory containing <name>/manifest.json (e.g. agent/extensions/web-assets)",
    )
    parser.add_argument("--name", help="Validate only this extension name")
    args = parser.parse_args()
    root = args.web_assets_dir.resolve()
    if not root.is_dir():
        parser.error(f"web assets directory does not exist: {root}")
    candidates = sorted(entry for entry in root.iterdir() if entry.is_dir())
    if args.name:
        candidates = [entry for entry in candidates if entry.name == args.name]
        if not candidates:
            print(f"FAIL extension {args.name!r} not found under {root}")
            return 1
    if not candidates:
        print(f"FAIL no web extensions found under {root}")
        return 1
    failures = 0
    for entry in candidates:
        manifest_path = entry / "manifest.json"
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            failures += 1
            print(f"FAIL {entry.name}: cannot read {manifest_path}: {exc}")
            continue
        errors = validate_manifest(manifest, root=entry, name=entry.name)
        if errors:
            failures += 1
            for error in errors:
                print(f"FAIL {entry.name}: {error}")
        else:
            print(f"PASS {manifest.get('name', entry.name)}: {manifest.get('ui')}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
