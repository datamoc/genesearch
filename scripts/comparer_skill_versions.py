#!/usr/bin/env python3
"""Compare les empreintes de deux arbres de skill sans copier leur contenu."""
import hashlib
import json
import sys
from pathlib import Path


def inventory(root):
    root = root.resolve()
    result = {}
    for path in root.rglob("*"):
        if not path.is_file() or "__pycache__" in path.parts:
            continue
        relative = path.relative_to(root).as_posix()
        result[relative] = {
            "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            "lines": sum(1 for _ in path.open("rb")),
            "bytes": path.stat().st_size,
        }
    return result


def main():
    if len(sys.argv) != 4:
        raise SystemExit("usage: comparer_skill_versions.py RACINE_A RACINE_B SORTIE.json")
    left_root, right_root, output = map(Path, sys.argv[1:])
    left = inventory(left_root)
    right = inventory(right_root)
    shared = sorted(left.keys() & right.keys())
    result = {
        "left_root": str(left_root.resolve()),
        "right_root": str(right_root.resolve()),
        "left_file_count": len(left),
        "right_file_count": len(right),
        "identical_files": [name for name in shared if left[name]["sha256"] == right[name]["sha256"]],
        "different_files": {
            name: {"left": left[name], "right": right[name]}
            for name in shared if left[name]["sha256"] != right[name]["sha256"]
        },
        "only_left": sorted(left.keys() - right.keys()),
        "only_right": sorted(right.keys() - left.keys()),
    }
    result["counts"] = {
        "identical": len(result["identical_files"]),
        "different": len(result["different_files"]),
        "only_left": len(result["only_left"]),
        "only_right": len(result["only_right"]),
    }
    output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({
        "counts": result["counts"],
        "different_files": sorted(result["different_files"]),
        "only_left": result["only_left"],
        "only_right": result["only_right"],
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
