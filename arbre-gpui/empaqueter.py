"""Construit les paquets d'une version, dans dist/ à la racine du dépôt.

    python arbre-gpui/empaqueter.py            # skill, et skill + exe sous Windows
    python arbre-gpui/empaqueter.py --skill    # skill seul

Seuls les fichiers suivis par git entrent dans les paquets, plus l'exécutable,
les lieux GeoNames et les licences des bibliothèques. L'exécutable est compilé
sans les chemins du poste, avec la bibliothèque C incluse.
"""
import hashlib
import json
import os
import re
import subprocess
import sys
import zipfile
from pathlib import Path

APP = Path(__file__).resolve().parent
REPO = APP.parent
DIST = REPO / "dist"
TARGET = "x86_64-pc-windows-msvc"
SKILL = "recherche-genealogique"

LISEZ_MOI = """Recherche généalogique {version} - skill et application Windows
===============================================================

recherche-genealogique\\   le skill et ses scripts Python
arbre-gpui\\               l'application : arbre-gpui.exe

1. Décompressez tout le dossier (ne lancez pas l'exe depuis le zip).
2. Créez votre base, avec Python 3.8 ou plus, depuis ce dossier :

     python recherche-genealogique\\scripts\\genealogie.py init arbre.db
     python recherche-genealogique\\scripts\\genealogie.py importer mon_arbre.ged arbre.db

3. Double-cliquez sur arbre-gpui\\arbre-gpui.exe. L'application cherche arbre.db
   à côté d'elle ou dans ce dossier. Vous pouvez aussi glisser une base sur l'exe.

L'exécutable n'est pas signé : Windows peut afficher un avertissement
SmartScreen. L'application n'utilise le réseau que dans la vue Filae,
à votre demande.

Pour installer le skill, copiez le dossier recherche-genealogique dans votre
dossier de skills, ou importez le fichier .skill de la même version.

Licences : LICENSE (MIT), arbre-gpui\\LICENCES-TIERCES.txt et
arbre-gpui\\data\\ATTRIBUTION.md. Données géographiques : GeoNames, CC BY 4.0.
"""


def run(*command, **options):
    return subprocess.run(command, cwd=APP, check=True, **options)


def tracked(folder):
    listing = subprocess.run(
        ["git", "ls-files", "-z", folder], cwd=REPO, check=True, capture_output=True
    ).stdout.decode("utf-8")
    return [REPO / name for name in listing.split("\0") if name]


def skill_files():
    return [
        (path, path.relative_to(REPO).as_posix())
        for path in tracked(SKILL)
        if "/evals/" not in path.as_posix()
    ]


def build():
    """Compile l'exécutable et vérifie qu'il ne contient aucun chemin du poste."""
    home = Path.home()
    cargo = Path(os.environ.get("CARGO_HOME", home / ".cargo"))
    rustup = Path(os.environ.get("RUSTUP_HOME", home / ".rustup"))
    flags = [
        f"--remap-path-prefix={REPO}=genesearch",
        f"--remap-path-prefix={cargo}=cargo",
        f"--remap-path-prefix={rustup}=rustup",
        f"--remap-path-prefix={home}=home",
        "-Ctarget-feature=+crt-static",
        "-Clink-arg=/PDBALTPATH:%_PDB%",
    ]
    env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    # Strip host paths embedded by C dependencies (e.g. aws-lc-sys __FILE__) on MSVC.
    trim = " ".join(
        f"/d1trimfile:{p}"
        for p in (
            f"{REPO}\\",
            f"{REPO.as_posix()}/",
            f"{cargo}\\",
            f"{cargo.as_posix()}/",
            f"{home}\\",
            f"{home.as_posix()}/",
        )
    )
    for var in ("CFLAGS", "CXXFLAGS", "CMAKE_C_FLAGS", "CMAKE_CXX_FLAGS"):
        env[var] = f"{env.get(var, '')} {trim}".strip()
    run("cargo", "build", "--release", "--locked", "--target", TARGET, env=env)
    exe = APP / "target" / TARGET / "release" / "arbre-gpui.exe"
    raw = exe.read_bytes()
    content = raw.lower()
    for private in {str(home), str(REPO), home.as_posix(), REPO.as_posix()}:
        for encoding in ("utf-8", "utf-16-le"):
            needle = private.lower().encode(encoding)
            pos = content.find(needle)
            if pos != -1:
                sample = raw[max(0, pos - 10):pos + 120].decode(encoding, errors="replace")
                sys.exit(f"L'exécutable contient un chemin du poste : {private} ({encoding}) -> {sample!r}")
    return exe


def third_party():
    """Textes des licences des bibliothèques compilées, sans doublon."""
    metadata = json.loads(
        run(
            "cargo", "metadata", "--format-version", "1", "--locked",
            "--filter-platform", TARGET, capture_output=True,
        ).stdout
    )
    used = {node["id"] for node in metadata["resolve"]["nodes"]}
    texts, summary = {}, []
    for package in sorted(metadata["packages"], key=lambda item: item["name"]):
        if package["id"] not in used or package["source"] is None:
            continue
        name = f"{package['name']} {package['version']}"
        summary.append(f"{name} - {package['license']} - {package['repository'] or ''}")
        for path in sorted(Path(package["manifest_path"]).parent.iterdir()):
            if path.is_file() and re.match(r"(licen[cs]e|copying|notice|unlicense)", path.name, re.I):
                text = path.read_text(encoding="utf-8", errors="replace").strip()
                texts.setdefault(text, []).append(name)
    root = run("rustc", "--print", "sysroot", capture_output=True, text=True).stdout.strip()
    for path in sorted((Path(root) / "share" / "doc" / "rust").glob("COPYRIGHT*")):
        if path.is_file() and path.suffix != ".html":
            texts.setdefault(path.read_text(encoding="utf-8").strip(), []).append("Rust")
    parts = ["Bibliothèques incluses dans arbre-gpui.exe", "", *summary]
    for text, names in texts.items():
        parts += ["", "=" * 78, ", ".join(names), "=" * 78, "", text]
    return "\n".join(parts) + "\n"


def write(name, files, texts=()):
    path = DIST / name
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for source, target in files:
            archive.write(source, target)
        for target, text in texts:
            # Bloc-notes : BOM et fins de ligne Windows.
            archive.writestr(target, text.replace("\n", "\r\n").encode("utf-8-sig"))
    print(hashlib.sha256(path.read_bytes()).hexdigest(), path.stat().st_size, name)


def main():
    skill = (REPO / SKILL / "SKILL.md").read_text(encoding="utf-8")
    version = re.search(r'version: "([^"]+)"', skill).group(1)
    cargo = re.search(r'^version = "([^"]+)"', (APP / "Cargo.toml").read_text(encoding="utf-8"), re.M)
    if cargo.group(1) != version:
        sys.exit(f"Versions différentes : skill {version}, application {cargo.group(1)}")
    DIST.mkdir(exist_ok=True)
    files = skill_files()
    for extension in ("skill", "zip"):
        write(f"{SKILL}-v{version}.{extension}", files)
    if "--skill" in sys.argv:
        return
    data = APP / "data"
    for name in ("FR.txt", "readme.txt"):
        if not (data / name).is_file():
            sys.exit(f"Fichier GeoNames absent : data/{name} (voir README.md)")
    exe = build()
    write(
        f"{SKILL}-v{version}-windows-x64.zip",
        files
        + [
            (REPO / "LICENSE", "LICENSE"),
            (exe, "arbre-gpui/arbre-gpui.exe"),
            (APP / "README.md", "arbre-gpui/README.md"),
            (data / "ATTRIBUTION.md", "arbre-gpui/data/ATTRIBUTION.md"),
            (data / "FR.txt", "arbre-gpui/data/FR.txt"),
            (data / "readme.txt", "arbre-gpui/data/readme.txt"),
            (
                data / "ne_110m_admin_0_countries.geojson",
                "arbre-gpui/data/ne_110m_admin_0_countries.geojson",
            ),
        ],
        [
            ("LISEZ-MOI.txt", LISEZ_MOI.format(version=version)),
            ("arbre-gpui/LICENCES-TIERCES.txt", third_party()),
        ],
    )


if __name__ == "__main__":
    main()
