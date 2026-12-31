r"""Inventory possible Pell release inputs offline (Python 3.11+).

Supply Cargo.lock and complete stdout captures from one unchanged checkout,
toolchain, target directory and feature selection, using an explicit TARGET:

  cargo metadata --locked --format-version 1 --filter-platform TARGET
  cargo build --locked --release --target TARGET -p pell-desktop \
      --bin pell-desktop --message-format=json

Pass the independently recorded SHA-256 of that build's unmodified executable
with --artifact-sha256. The digest and capture provenance are caller assertions.
Use standard Cargo output directories without a separate build directory.
Keep raw records private. Only crates.io and local workspace members are
supported. Metadata can include extra dependencies and unified features.
Review gaps against the original capture. Exit 1 indicates gaps, 2 invalid input.

Host tools can generate shipped material. This report proves neither linkage
nor archive bytes, runtime coverage, corresponding source or license clearance.
"""

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path, PurePosixPath


REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
DESKTOP = "pell-desktop"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def token(value):
    require(re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.+@-]*", value), "invalid identifier")
    return value


def digest(value):
    require(re.fullmatch("[0-9a-f]{64}", value), "invalid SHA-256")
    return value


def index(rows, key):
    result = {}
    for row in rows:
        identity = key(row)
        require(identity not in result, "duplicate identity")
        result[identity] = row
    return result


def identity(package):
    return token(package["name"]), token(package["version"]), package.get("source")


def path(value):
    return PurePosixPath(value.replace("\\", "/"))


def classify(record, directory, target):
    kind = record["target"]["kind"]
    files = [path(name) for name in record["filenames"]]
    require(files and record["profile"]["test"] is False, "missing or test artifact")
    if kind == ["custom-build"]:
        require(all(f.is_relative_to(directory / "release/build") for f in files),
                "unexpected build script location")
        return "host-build"
    if all(f.is_relative_to(directory / "release/deps") for f in files):
        return "host-build"
    require(kind != ["proc-macro"] and
            all(f.is_relative_to(directory / target / "release") for f in files),
            "unexpected target or profile")
    return "possible-shipped"


def inventory(metadata, messages, lock, target, artifact_sha256):
    token(target)
    digest(artifact_sha256)
    directory = path(metadata["target_directory"])
    packages = index(metadata["packages"], lambda p: p["id"])
    nodes = index(metadata["resolve"]["nodes"], lambda n: n["id"])
    locked = index(lock["package"], identity)
    members = set(metadata["workspace_members"])
    roots = [p for p in members if packages[p]["name"] == DESKTOP]
    require(len(roots) == 1, "expected one desktop workspace member")
    root = roots[0]
    require(packages[root]["source"] is None and identity(packages[root]) in locked,
            "desktop version absent from lock")
    executable = DESKTOP + (".exe" if "windows" in target else "")
    expected = directory / target / "release" / executable
    gaps = set()
    units = {}
    scripts = set()
    finished = False
    binary = None
    for message in messages:
        require(not finished, "record after build completion")
        reason = message["reason"]
        if reason == "build-finished":
            require(message["success"] is True, "failed build")
            finished = True
            continue
        if reason == "build-script-executed":
            require(message["package_id"] in packages, "unknown build script package")
            scripts.add(message["package_id"])
            continue
        if reason == "compiler-message":
            continue
        require(reason == "compiler-artifact", "unknown build record")
        key = message["package_id"]
        require(key in packages and key in nodes, "unknown artifact package")
        unit = message["target"]
        require(isinstance(unit["kind"], list) and unit["kind"] and
                any(t["name"] == unit["name"] and t["kind"] == unit["kind"]
                    for t in packages[key]["targets"]), "unknown package target")
        role = classify(message, directory, target)
        features = message["features"]
        require(isinstance(features, list), "missing artifact features")
        enabled = tuple(sorted(token(f) for f in features))
        require(isinstance(nodes[key]["features"], list), "missing resolved features")
        if not set(enabled).issubset(nodes[key]["features"]):
            gaps.add("artifact features absent from metadata")
        if message["executable"] is not None and unit["kind"] != ["custom-build"]:
            require(binary is None and key == root and unit["kind"] == ["bin"]
                    and unit["name"] == DESKTOP and path(message["executable"]) == expected
                    and expected in map(path, message["filenames"]), "unexpected executable")
            binary = enabled
        units.setdefault(key, set()).add((role, token(unit["name"]),
                                          tuple(map(token, unit["kind"])), enabled))
    require(finished and binary is not None, "missing completion or desktop executable")

    # Filter out other workspace roots and dev edges. Even this graph can
    # overestimate the selected build, so missing observations need review.
    reachable = set()
    pending = [root]
    while pending:
        key = pending.pop()
        if key in reachable:
            continue
        reachable.add(key)
        for dep in nodes[key]["deps"]:
            if any(k["kind"] != "dev" for k in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    observed = units.keys() | scripts
    if observed - reachable:
        gaps.add("artifact outside desktop dependency graph")

    rows = []
    for key in sorted(reachable | observed):
        package = packages[key]
        name, version, source = identity(package)
        kinds_seen = {kinds for _, _, kinds, _ in units.get(key, ())}
        if key in scripts and ("custom-build",) not in kinds_seen:
            gaps.add("missing build script artifact")
        if not kinds_seen - {("custom-build",)}:
            gaps.add("missing compiler artifact")
        if source is None and key in members:
            continue
        if source != REGISTRY:
            gaps.add("unsupported package source")
            continue
        require(key == f"{REGISTRY}#{name}@{version}", "inconsistent registry package ID")
        entry = locked.get((name, version, source))
        require(entry is not None, "missing exact lock entry")
        checksum = digest(entry["checksum"])
        if package.get("checksum") is not None:
            require(package["checksum"] == checksum, "conflicting checksum")
        license_text = package.get("license")
        if not license_text or not re.fullmatch(r"[A-Za-z0-9.()+ -]+", license_text):
            gaps.add("missing or unsupported license declaration")
            license_text = None
        rows.append({
            "package_id": key, "name": name, "version": version, "source": source,
            "locked_checksum": checksum, "declared_license": license_text,
            "license_file_declared": bool(package.get("license_file")),
            "artifacts": [
                {"role": role, "name": label, "kind": kinds, "features": features}
                for role, label, kinds, features in sorted(units.get(key, ()))
            ],
        })
    if not rows:
        gaps.add("no registry inputs")
    return {
        "target": target, "profile": "release", "executable": executable,
        "version": token(packages[root]["version"]), "features": binary,
        "reported_artifact_sha256": artifact_sha256, "registry_inputs": rows,
        "gaps": sorted(gaps),
        "unverified": ["archive bytes", "linkage", "runtime inputs",
                       "generated material", "license obligations", "corresponding source"],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("metadata", type=Path)
    parser.add_argument("build", type=Path)
    parser.add_argument("lock", type=Path)
    parser.add_argument("--target", required=True)
    parser.add_argument("--artifact-sha256", required=True)
    args = parser.parse_args()
    try:
        metadata = json.loads(args.metadata.read_bytes())
        lock = tomllib.loads(args.lock.read_text(encoding="utf-8"))
        with args.build.open(encoding="utf-8") as stream:
            report = inventory(metadata, map(json.loads, stream), lock,
                               args.target, args.artifact_sha256)
    except (OSError, KeyError, TypeError, AttributeError, ValueError, RecursionError):
        print("Invalid or inconsistent Cargo evidence. Check capture assumptions.", file=sys.stderr)
        return 2
    print(json.dumps(report, indent=2, sort_keys=True))
    return int(bool(report["gaps"]))


if __name__ == "__main__":
    sys.exit(main())
