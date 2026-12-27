#!/usr/bin/env python3
"""Check the CLI dependency tree and first-party layer edges."""
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
LAYERS = {
    "opclook-contract": set(),
    "opclook-backend": {"opclook-contract"},
    "opclook-engine": {"opclook-contract", "opclook-backend"},
    "opclook-locale": {"opclook-contract"},
    "opclook-control": set(),
    "opclook-cli": {"opclook-control"},
    "opclook-engine-probe": {"opclook-contract", "opclook-engine", "opclook-locale"},
    "opclook": {"opclook-control", "opclook-contract", "opclook-engine", "opclook-locale"},
}


def cargo(*args):
    return subprocess.check_output(
        ["cargo", *args, "--locked"], cwd=ROOT, text=True, encoding="utf-8"
    )


def check_cli(target):
    tree = cargo("tree", "-p", "opclook-cli", "--target", target,
                 "--edges", "normal", "--prefix", "none", "--format", "{p}")
    names = {line.split()[0] for line in tree.splitlines() if line.split()}
    if "opclook-cli" not in names:
        raise SystemExit("CLI package missing from dependency tree")
    # Include each Rune subcrate, even when it bypasses the GUI facade.
    forbidden = {name for name in names if name.startswith("rune-")}
    forbidden |= names.intersection({"rune", "rfd", "winit", "egui", "eframe", "egui_extras", "egui-winit"})
    forbidden |= {n for n in names if n.startswith(("async-opcua", "opcua", "opc_da_", "tokio", "rustls", "openssl", "opclook-"))
                  and n not in {"opclook-cli", "opclook-control"}}
    if forbidden:
        raise SystemExit("CLI has forbidden runtime dependencies: " + ", ".join(sorted(forbidden)))


def check_layers():
    metadata = json.loads(cargo("metadata", "--no-deps", "--format-version", "1"))
    packages = {p["name"]: p for p in metadata["packages"]}
    for name, permitted in LAYERS.items():
        package = packages.get(name)
        if package is None:
            raise SystemExit("missing expected layer: " + name)
        dependencies = {d["name"] for d in package["dependencies"]
                        if d["name"] in LAYERS and d["kind"] is None}
        if dependencies - permitted:
            raise SystemExit(f"forbidden dependencies for {name}: {sorted(dependencies - permitted)}")


def check_gui():
    patterns = [
        re.compile(r"\bGateway\s*::\s*(new|default)\s*\("),
        re.compile(r"\b(?:ua|da)::spawn\s*\("),
        re.compile(r"\b(?:gateway|worker)\s*\.\s*(send|try_recv)\s*\("),
        re.compile(r"\b(?:DaRouteManager|RouteService|ResolverPool)\b"),
        re.compile(r"\.\s*(?:prepare_host|prepare_resolved)\s*\("),
    ]
    source = ROOT / "src"
    for module in ("app", "rune_ui"):
        if not (source / f"{module}.rs").is_file() and not (source / module / "mod.rs").is_file():
            raise SystemExit(f"GUI source guard cannot locate {module}")
    violations = []
    for path in source.rglob("*.rs"):
        if path.name == "tests.rs":
            continue
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if not line.lstrip().startswith("//") and any(pattern.search(line) for pattern in patterns):
                violations.append(f"{path.relative_to(ROOT)}:{number}")
    if violations:
        raise SystemExit("GUI executes a backend worker directly: " + ", ".join(violations))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: check-cli-boundary.py TARGET")
    check_cli(sys.argv[1])
    check_layers()
    check_gui()
    print("CLI dependencies and first-party boundaries: OK")
