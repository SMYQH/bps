#!/usr/bin/env python3
"""Check that a standalone source checkout contains no private deployment files."""

from pathlib import Path, PurePosixPath
import subprocess
import sys


ROOT = Path(__file__).resolve().parent.parent
TOP_FILES = {
    ".gitattributes", ".gitignore", "README.md", "oauth.example.json", ".env.example",
    "Cargo.toml", "Cargo.lock", "index.html", "package.json", "tsconfig.json",
    "pnpm-lock.yaml", "pnpm-workspace.yaml", "vite.config.ts", "components.json",
}
SCRIPTS = {"check-standalone-boundary.py", "package-windows.ps1"}
DESKTOP = {
    "src-tauri/tauri.conf.json", "src-tauri/build.rs", "src-tauri/Cargo.toml", "src-tauri/app.manifest",
    "src-tauri/capabilities/main.json", "src-tauri/icons/icon.ico",
    "src-tauri/installer-hooks.nsh", "src-tauri/examples/verify_update.rs",
    "src-tauri/migrations/001_init.sql", "src-tauri/migrations/002_cached_input.sql", "crates/bridge/Cargo.toml",
    "src/mark.svg", "tests/release.ps1", "tests/codex_probe.py",
    "tests/fixtures/integration-notes.md",
    "playwright.config.ts", "tests/ui/desktop.ts", "tests/ui/desktop.pw.ts",
}


def allowed(path):
    parts = PurePosixPath(path).parts
    if path in DESKTOP:
        return True
    if path.startswith(("src-tauri/src/", "crates/bridge/src/", "crates/bridge/tests/")):
        return path.endswith(".rs")
    if parts[0] == "src":
        return path.endswith((".ts", ".tsx", ".css"))
    if len(parts) == 1:
        return path in TOP_FILES
    if len(parts) == 3 and parts[:2] == (".github", "workflows"):
        return parts[2] == "ci.yml"
    if len(parts) == 2 and parts[0] == "scripts":
        return parts[1] in SCRIPTS
    return False


def main():
    result = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    )
    paths = sorted(set(result.stdout.decode().strip("\0").split("\0")))
    problems = []
    for name in paths:
        if not name:
            continue
        path = ROOT / name
        if not allowed(name):
            problems.append(f"unexpected distribution path: {name}")
            continue
        if any(p.is_symlink() or (hasattr(p, "is_junction") and p.is_junction())
               for p in (path, *path.parents) if p.is_relative_to(ROOT)):
            problems.append(f"symlink is not a standalone source file: {name}")
            continue
        if not path.exists():  # A staged deletion is absent from the next commit.
            continue
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    print(f"Standalone source boundary passed ({len(paths)} files).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
