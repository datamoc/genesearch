"""Extraire des vues nommées d’un ZIP AD12, sans réseau ni écrasement silencieux.

Usage : python extraire_zip_ad12.py ARCHIVE.zip DOSSIER_DESTINATION VUE [VUE ...]
Les VUE sont des noms de fichiers exacts ou des numéros (001, 1, 019).
"""
import hashlib
import json
import sys
import zipfile
from pathlib import Path


def sha256_bytes(content):
    return hashlib.sha256(content).hexdigest()


def main():
    if len(sys.argv) < 4:
        raise SystemExit("usage: python extraire_zip_ad12.py ARCHIVE.zip DESTINATION VUE [VUE ...]")
    archive_path = Path(sys.argv[1]).resolve()
    destination = Path(sys.argv[2]).resolve()
    requested = sys.argv[3:]
    with zipfile.ZipFile(archive_path) as archive:
        names = {info.filename for info in archive.infolist() if not info.is_dir()}
        selected = []
        for value in requested:
            if value in names:
                name = value
            else:
                number = int(value)
                matches = [name for name in names if name.rsplit("_", 1)[-1] == f"{number:03d}.jpg"]
                if len(matches) != 1:
                    raise RuntimeError(f"Vue {value} : {len(matches)} correspondance(s)")
                name = matches[0]
            if Path(name).name != name or ".." in Path(name).parts:
                raise RuntimeError(f"Nom de vue refusé : {name}")
            selected.append(name)
        destination.mkdir(parents=True, exist_ok=True)
        results = []
        for name in selected:
            content = archive.read(name)
            target = destination / Path(name).name
            digest = sha256_bytes(content)
            if target.exists():
                if sha256_bytes(target.read_bytes()) != digest:
                    raise RuntimeError(f"Destination différente déjà présente : {target}")
                status = "identique"
            else:
                target.write_bytes(content)
                status = "extrait"
            results.append({"source": name, "target": str(target), "sha256": digest, "status": status})
    print(json.dumps(results, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
