"""Lister un ZIP AD12 sans extraction ni réseau.

Usage : python inspecter_zip_ad12.py ARCHIVE.zip
"""
import hashlib
import json
import sys
import zipfile
from pathlib import Path


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python inspecter_zip_ad12.py ARCHIVE.zip")
    path = Path(sys.argv[1]).resolve()
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        entries = [
            {
                "name": info.filename,
                "size": info.file_size,
                "compressed": info.compress_size,
                "directory": info.is_dir(),
            }
            for info in infos
        ]
    print(json.dumps({
        "path": str(path),
        "sha256": digest.hexdigest(),
        "count": len(entries),
        "total_size": sum(item["size"] for item in entries),
        "entries": entries,
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
