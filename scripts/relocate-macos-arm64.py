#!/usr/bin/env python3
"""Relocate the local ZWO Camera Studio arm64 runtime on macOS.

Only copies inside a temporary directory are edited. The original runtime is
retained as a backup after successful validation. No third-party code is
included in this script. This is not a license or notarization check.
"""
import argparse
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from collections import deque
from pathlib import Path

LOAD_COMMANDS = {
    "LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB",
    "LC_LOAD_UPWARD_DYLIB", "LC_LAZY_LOAD_DYLIB",
}
SEEDS = ("ffmpeg", "libASICamera2.dylib", "mediamtx")


def run(*args, capture=True):
    p = subprocess.run([str(x) for x in args], check=True, text=True,
                       stdout=subprocess.PIPE if capture else None,
                       stderr=subprocess.PIPE if capture else None)
    return p.stdout if capture else ""


def system_path(name):
    return name.startswith(("/usr/lib/", "/System/Library/"))


def parse_commands(output):
    deps, rpaths, identity = [], [], None
    command = None
    for line in output.splitlines():
        line = line.strip()
        if line.startswith("cmd "):
            command = line[4:]
        elif command in LOAD_COMMANDS or command == "LC_ID_DYLIB":
            m = re.fullmatch(r"name (.*) \(offset \d+\)", line)
            if m:
                if command == "LC_ID_DYLIB":
                    identity = m.group(1)
                else:
                    deps.append(m.group(1))
                command = None
        elif command == "LC_RPATH":
            m = re.fullmatch(r"path (.*) \(offset \d+\)", line)
            if m:
                rpaths.append(m.group(1))
                command = None
    return deps, rpaths, identity


def inspect(path):
    archs = run("lipo", "-archs", path).split()
    if archs != ["arm64"]:
        raise RuntimeError(f"Expected a native arm64-only Mach-O: {path} ({archs})")
    return parse_commands(run("otool", "-arch", "arm64", "-l", path))


def expand(name, loader, executable):
    if name.startswith("@loader_path/"):
        return loader / name.removeprefix("@loader_path/")
    if name.startswith("@executable_path/"):
        return executable / name.removeprefix("@executable_path/")
    if name.startswith("/"):
        return Path(name)
    raise RuntimeError(f"Unsupported relative path: {name}")


def resolve(name, source, origin, rpaths, executable):
    # Already-relocated runtime files take precedence for loader-relative refs.
    if name.startswith("@rpath/"):
        suffix = name.removeprefix("@rpath/")
        candidates = [expand(r, origin.parent, executable) / suffix for r in rpaths]
    elif name.startswith("@loader_path/"):
        candidates = [expand(name, p.parent, executable) for p in (source, origin)]
    else:
        candidates = [expand(name, origin.parent, executable)]
    for path in candidates:
        if path.is_file():
            return path.resolve(strict=True)
    raise RuntimeError(f"Cannot resolve {name} from {source}: {candidates}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", nargs="?", default="dist/macos-arm64")
    args = parser.parse_args()
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise RuntimeError("Run on native Apple Silicon macOS.")
    root = Path(args.bundle).resolve(strict=True)
    runtime = root / "runtime"
    if not runtime.is_dir() or runtime.is_symlink():
        raise RuntimeError(f"Missing regular runtime directory: {runtime}")
    exe = root / "zwo-camera-studio"
    deps, rpaths, _ = inspect(exe)
    if any(not system_path(d) for d in deps) or any(not system_path(r) for r in rpaths):
        raise RuntimeError("The Rust executable itself has non-system dependencies; inspect it first.")
    # Use original helper locations only to resolve loader-relative references.
    origins = {}
    for name in SEEDS:
        p = runtime / name
        if not p.is_file():
            raise RuntimeError(f"Missing staged file: {p}")
        if name == "libASICamera2.dylib":
            other = Path(os.environ.get("ZWO_SDK", "vendor/zwo/macos-arm64/libASICamera2.dylib"))
        else:
            other = Path(os.environ.get("ZWO_" + name.upper()) or shutil.which(name) or p)
        origins[name] = other.resolve() if other.is_file() else p.resolve()

    work = Path(tempfile.mkdtemp(prefix=".relocation-", dir=root))
    new = work / "runtime"
    new.mkdir()
    sources = {}
    plans = {}
    queue = deque()
    try:
        def add(source, name, origin, executable):
            source = source.resolve(strict=True)
            if name in sources:
                if sources[name] != source:
                    # Reject ambiguous flattened library names rather than overwrite.
                    raise RuntimeError(f"Library name collision: {name}: {sources[name]} vs {source}")
                return
            sources[name] = source
            shutil.copyfile(source, new / name)
            (new / name).chmod(0o755)
            queue.append((name, source, origin, executable))

        for name in SEEDS:
            # The SDK is loaded by the Rust executable, media helpers run separately.
            executable = root if name == "libASICamera2.dylib" else origins[name].parent
            add(runtime / name, name, origins[name], executable)
        while queue:
            name, source, origin, executable = queue.popleft()
            deps, rpaths, identity = inspect(new / name)
            changes = []
            for dep in dict.fromkeys(deps):
                if system_path(dep):
                    continue
                resolved = resolve(dep, source, origin, rpaths, executable)
                if system_path(str(resolved)):
                    replacement = str(resolved)
                else:
                    # Keep the filename referenced by the loader, not the symlink target name.
                    dest = Path(dep).name
                    add(resolved, dest, resolved, executable)
                    replacement = "@loader_path/" + dest
                if dep != replacement:
                    changes += ["-change", dep, replacement]
            if identity is not None and identity != "@loader_path/" + name:
                changes += ["-id", "@loader_path/" + name]
            for rpath in dict.fromkeys(rpaths):
                changes += ["-delete_rpath", rpath]
            plans[name] = changes

        for name, changes in plans.items():
            path = new / name
            if changes:
                print(f"Relocating {name}", flush=True)
                run("install_name_tool", *changes, path, capture=False)
                run("codesign", "--force", "--sign", "-", path, capture=False)
            try:
                run("codesign", "--verify", "--strict", path)
            except subprocess.CalledProcessError:
                run("codesign", "--force", "--sign", "-", path, capture=False)
                run("codesign", "--verify", "--strict", path)
            deps, rpaths, _ = inspect(path)
            for dep in deps:
                if system_path(dep):
                    continue
                if not dep.startswith("@loader_path/") or not (new / dep.removeprefix("@loader_path/")).is_file():
                    raise RuntimeError(f"External dependency remains: {name}: {dep}")
            if rpaths:
                raise RuntimeError(f"Unexpected remaining LC_RPATH: {name}: {rpaths}")
        # Smoke tests: exercise the copies before replacing the original runtime.
        run(new / "ffmpeg", "-version")
        run(new / "mediamtx", "--version")
        backup = root / ("runtime-backup-" + work.name.removeprefix(".relocation-"))
        runtime.rename(backup)
        try:
            new.rename(runtime)
            # Check SDK loading using the real app and relocated runtime.
            # Explicitly ignore path overrides for the smoke test.
            env = dict(os.environ)
            for key in ("ZWO_SDK", "ZWO_FFMPEG", "ZWO_MEDIAMTX"):
                env.pop(key, None)
            subprocess.run([str(exe), "info"], cwd=root, env=env, check=True)
        except BaseException:
            if runtime.exists():
                runtime.rename(new)
            backup.rename(runtime)
            raise
        print(f"\nOK: {len(sources)} Mach-O files in {runtime}")
        print(f"Original runtime kept at {backup}")
        print("Static linked-dependency audit and smoke tests passed. Clean-Mac test still required.")
    finally:
        shutil.rmtree(work)


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, subprocess.CalledProcessError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        if isinstance(error, subprocess.CalledProcessError) and error.stderr:
            print(error.stderr, file=sys.stderr)
        sys.exit(1)
