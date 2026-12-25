"""Writes THIRD-PARTY-LICENSES.txt: the licenses of everything inside the Windows program.

Run it from the project folder after changing Cargo.toml or Cargo.lock:
    python installer/third_party.py
"""
import json
import pathlib
import subprocess
import sys

TARGET = "x86_64-pc-windows-msvc"
EXTRA = pathlib.Path("installer/extra-licenses")
# Packages published without a license file; the text comes from their repositories.
MISSING = {
    "accesskit": "accesskit", "clipboard-win": "clipboard-win", "profiling": "profiling",
    **{name: "egui" for name in ("ecolor", "eframe", "egui", "egui-winit", "egui_glow",
                                 "egui_system_font_provider", "emath", "epaint", "epaint_default_fonts")},
}
WORDS = ("license", "licence", "copying", "notice", "copyright", "unlicense")


def cargo(*args):
    return subprocess.run(["cargo", *args, "--locked"], capture_output=True, check=True, encoding="utf-8").stdout


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(WORDS))
    license = package["license"] or ""
    mit = [f for f in files if "mit" in f.name.lower()]
    # Where the license may be chosen, MIT is the choice.
    if mit and " AND " not in license:
        files = mit
    if package["name"] in MISSING:
        files.append(EXTRA / (MISSING[package["name"]] + ".txt"))
    files += sorted((folder / "fonts").glob("*.txt"))
    if not files:
        sys.exit(f"No license text for {package['name']} {package['version']} ({license})")
    return [f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip() for f in files]


def main():
    tree = cargo("tree", "--target", TARGET, "-e", "normal", "--prefix", "none", "--format", "{p}")
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    packages = [p for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]
                if p["source"] and (p["name"], "v" + p["version"]) in used]
    groups = {(EXTRA / "rust.txt").read_text(encoding="utf-8").replace("\r\n", "\n").strip(): ["Rust standard library"]}
    lines = []
    for p in sorted(packages, key=lambda p: p["name"].lower()):
        name = f"{p['name']} {p['version']}"
        lines.append(f"{name}  |  {p['license']}  |  https://crates.io/crates/{p['name']}/{p['version']}")
        for text in texts(p):
            groups.setdefault(text, []).append(name)
    out = ["CUK-CUK MODBUS contains these libraries and fonts by other authors.",
           "They are used unchanged; the source code of each is at the address given.", "",
           "Rust standard library  |  MIT OR Apache-2.0  |  https://github.com/rust-lang/rust", *lines]
    for text, names in groups.items():
        out += ["", "=" * 78, "For: " + ", ".join(names), "=" * 78, "", text]
    pathlib.Path("THIRD-PARTY-LICENSES.txt").write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
    print(len(packages), "packages,", len(groups), "license texts")


main()
