"""Check that the binding version matches the lamlet crate it depends on."""

import sys
import tomllib
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]


def load(path: Path) -> dict[str, Any]:
    with path.open("rb") as file:
        return tomllib.load(file)


def main() -> int:
    workspace = load(ROOT / "Cargo.toml")["workspace"]["package"]["version"]
    crate = load(ROOT / "crates" / "lamlet-python" / "Cargo.toml")
    version = crate["package"]["version"]
    dependency = crate["dependencies"]["lamlet"]["version"]
    errors = []
    if version != workspace:
        errors.append(f"crates/lamlet-python/Cargo.toml version {version!r} does not match workspace {workspace!r}")
    if dependency != f"={workspace}":
        errors.append(f"lamlet dependency {dependency!r} is not the workspace version {f'={workspace}'!r}")
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"lamlet {workspace}: binding and dependency versions match")
    return 0


if __name__ == "__main__":
    sys.exit(main())
