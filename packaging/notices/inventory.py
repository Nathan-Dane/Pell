r"""Inventory possible Pell release inputs offline (Python 3.11+).

Supply Cargo.lock and complete stdout captures from one unchanged checkout,
toolchain, target directory and feature selection, using an explicit TARGET:

  cargo metadata --locked --format-version 1 --filter-platform TARGET
  cargo build --locked --release --target TARGET -p pell-desktop \
      --bin pell-desktop --message-format=json

Pass the independently recorded SHA-256 of that build's unmodified executable
with --artifact-sha256. The digest and capture provenance are caller assertions.
Use standard Cargo layout. Supply the absolute --build-directory recorded
for this build if separate and absent from metadata. The final executable
always uses target_directory. Paths are checked lexically without filesystem
access. Cargo uses different hashes for script compilation and execution,
so preserve the complete single-build stream as provenance.
Keep raw records private. Only crates.io and local workspace members are
supported. Metadata can include extra dependencies and unified features.
Review gaps against the original capture. Exit 1 indicates gaps, 2 invalid input.

Optionally pass --archives with JSON from archives.py for the same lock.
Only target inventory rows are matched. Candidate hashes refer back to the
private archive report for manual review. Its contents are caller assertions.

Host tools can generate shipped material. This report proves neither linkage
nor archive bytes, runtime coverage, corresponding source or license clearance.
"""

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path, PurePosixPath

from archives import MAX_NOTICE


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
    require(isinstance(value, str), "missing Cargo path")
    result = PurePosixPath(value.replace("\\", "/"))
    require((result.is_absolute() or re.match(r"^[A-Za-z]:/", str(result)))
            and ".." not in result.parts and "\0" not in value, "invalid Cargo path")
    return result


HOST = "host-build"
TARGET = "possible-shipped"


def script_role(filename, package, releases):
    folder = filename.parent
    name, _, suffix = folder.name.rpartition("-")
    require(name == package["name"] and re.fullmatch("[0-9a-f]+", suffix),
            "wrong build script package")
    for role, release in releases.items():
        if folder.parent == release / "build":
            return role
    raise ValueError("unexpected build script location")


def classify(record, package, releases, executable):
    kind = record["target"]["kind"]
    files = [path(name) for name in record["filenames"]]
    require(files and record["profile"]["test"] is False, "missing or test artifact")
    if record["executable"] is not None:
        require(path(record["executable"]) in files, "unlisted executable")
    if kind == ["bin"]:
        require(path(record["executable"]) == executable and
                all(f.parent == executable.parent for f in files), "unexpected executable")
        return TARGET
    if kind == ["custom-build"]:
        require(all(script_role(f, package, releases) == HOST for f in files),
                "unexpected build script location")
        return HOST
    require(record["executable"] is None, "unexpected executable")
    for role, release in releases.items():
        if all(f.parent == release / "deps" for f in files):
            require(role == HOST or kind != ["proc-macro"], "unexpected proc-macro target")
            return role
    raise ValueError("unexpected target or profile")


def required_roles(root, packages, nodes):
    # A dependency may be needed on both sides. Once on the host, even
    # ordinary dependencies of a build tool or proc macro stay on the host.
    required = {}
    pending = [(root, TARGET)]
    while pending:
        key, role = pending.pop()
        roles = required.setdefault(key, set())
        if role in roles:
            continue
        roles.add(role)
        for dep in nodes[key]["deps"]:
            child = dep["pkg"]
            require(dep["dep_kinds"], "missing dependency kind")
            for edge in dep["dep_kinds"]:
                kind = edge["kind"]
                if kind == "dev":
                    continue
                require(kind in (None, "build"), "unknown dependency kind")
                macro = any(t["kind"] == ["proc-macro"] for t in packages[child]["targets"])
                pending.append((child, HOST if kind == "build" or macro else role))
    return required


def inventory(metadata, messages, lock, target, artifact_sha256, build_directory=None):
    token(target)
    digest(artifact_sha256)
    directory = path(metadata["target_directory"])
    build = path(build_directory) if build_directory is not None else directory
    if "build_directory" in metadata:
        recorded = path(metadata["build_directory"])
        require(build_directory is None or recorded == build, "conflicting build directories")
        build = recorded
    releases = {HOST: build / "release", TARGET: build / target / "release"}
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
    scripts = {}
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
            key = message["package_id"]
            require(key in packages and key in nodes, "unknown build script package")
            output = path(message.get("out_dir"))
            require(output.name == "out", "unexpected build script output")
            scripts.setdefault(key, set()).add(script_role(output, packages[key], releases))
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
        role = classify(message, packages[key], releases, expected)
        features = message["features"]
        require(isinstance(features, list), "missing artifact features")
        enabled = tuple(sorted(token(f) for f in features))
        require(isinstance(nodes[key]["features"], list), "missing resolved features")
        if not set(enabled).issubset(nodes[key]["features"]):
            gaps.add("artifact features absent from metadata")
        if unit["kind"] == ["bin"]:
            require(binary is None and key == root and unit["name"] == DESKTOP,
                    "unexpected executable")
            binary = enabled
        units.setdefault(key, set()).add((role, token(unit["name"]),
                                          tuple(map(token, unit["kind"])), enabled))
    require(finished and binary is not None, "missing completion or desktop executable")

    # Filter out other workspace roots and dev edges. Even this graph can
    # overestimate the selected build, so missing observations need review.
    required = required_roles(root, packages, nodes)
    if units.keys() - required.keys():
        gaps.add("artifact outside desktop dependency graph")

    rows = []
    for key in sorted(required.keys() | units.keys() | scripts.keys()):
        package = packages[key]
        name, version, source = identity(package)
        artifacts = units.get(key, ())
        roles = {role for role, _, kinds, _ in artifacts if kinds != ("custom-build",)}
        if not roles:
            gaps.add("missing compiler artifact")
        elif required.get(key, set()) - roles:
            gaps.add("missing compiler artifact for required role")
        declared = any(t["kind"] == ["custom-build"] for t in package["targets"])
        if (declared and artifacts) or key in scripts:
            compiled = {f for _, _, kinds, f in artifacts if kinds == ("custom-build",)}
            needed = {f for _, _, kinds, f in artifacts if kinds != ("custom-build",)}
            require(declared and roles and compiled == needed and scripts.get(key) == roles,
                    "missing or stale build script evidence")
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


def match_archives(report, archives):
    """Attach evidence without copying private paths or treating it as clearance."""
    packages = archives["packages"]
    require(isinstance(packages, list), "expected archive packages")
    registry = index((row for row in packages if row["source"] == REGISTRY), identity)
    gaps = set(report["gaps"])
    for row in report["registry_inputs"]:
        archive = registry.get(identity(row))
        checksum = row["locked_checksum"]
        if archive is None or archive["status"] == "missing":
            problem = "missing archive evidence"
        elif archive["status"] != "verified":
            problem = "unverified archive evidence"
        elif (archive["expected_sha256"] != checksum
              or archive["archive_sha256"] != checksum):
            problem = "archive checksum mismatch"
        else:
            candidates = archive["candidates"]
            require(isinstance(candidates, list) and isinstance(archive["gaps"], list),
                    "invalid archive report")
            files = index(candidates, lambda item: item["path"])
            declared = archive["metadata"]["license-file"]
            require(declared is None or isinstance(declared, str), "invalid license file")
            hashes = []
            for name, item in files.items():
                require(isinstance(name, str) and name and type(item["bytes"]) is int
                        and item["bytes"] >= 0, "invalid archive candidate")
                hashes.append(digest(item["sha256"]))
            if (not files or archive["gaps"] or any(not item["bytes"] for item in candidates)
                    or (declared is not None and declared not in files)
                    or row["declared_license"] != archive["metadata"]["license"]
                    or row["license_file_declared"] != (declared is not None)):
                problem = "incomplete archive notices"
            # notice_bytes selects by digest within one pinned crate.
            elif len(set(hashes)) != len(hashes):
                problem = "ambiguous notice digest"
            elif any(item["bytes"] > MAX_NOTICE for item in candidates):
                problem = "notice size limit exceeded"
            else:
                row["archive_evidence"] = {"status": "matched", "candidate_sha256": sorted(hashes)}
                continue
        row["archive_evidence"] = {"status": problem}
        gaps.add(problem)
    report["gaps"] = sorted(gaps)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("metadata", type=Path)
    parser.add_argument("build", type=Path)
    parser.add_argument("lock", type=Path)
    parser.add_argument("--archives", type=Path, help="optional archives.py JSON report")
    parser.add_argument("--target", required=True)
    parser.add_argument("--build-directory")
    parser.add_argument("--artifact-sha256", required=True)
    args = parser.parse_args()
    try:
        metadata = json.loads(args.metadata.read_bytes())
        lock = tomllib.loads(args.lock.read_text(encoding="utf-8"))
        with args.build.open(encoding="utf-8") as stream:
            report = inventory(metadata, map(json.loads, stream), lock,
                               args.target, args.artifact_sha256, args.build_directory)
        if args.archives is not None:
            match_archives(report, json.loads(args.archives.read_bytes()))
    except (OSError, KeyError, TypeError, AttributeError, ValueError, RecursionError):
        print("Invalid or inconsistent Cargo or archive evidence.", file=sys.stderr)
        return 2
    print(json.dumps(report, indent=2, sort_keys=True))
    return int(bool(report["gaps"]))


if __name__ == "__main__":
    sys.exit(main())
