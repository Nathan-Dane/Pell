"""Inventory local crates.io source archives for manual notice review (Python 3.11+)."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import tarfile
import tomllib
import zlib

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MIB = 1024 * 1024
MAX_ARCHIVE = 32 * MIB
MAX_TAR = 128 * MIB
MAX_HEADERS = 20000
MAX_MANIFEST = MIB
MAX_NOTICE = 4 * MIB
NUMBER = r"(?:0|[1-9][0-9]*)"
PRE = rf"(?:{NUMBER}|[0-9]*[A-Za-z-][A-Za-z0-9-]*)"
VERSION = re.compile(
    rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-{PRE}(?:\.{PRE})*)?"
    r"(?:\+[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*)?"
)
CANDIDATE = re.compile(r"(?:LICENSE|LICENCE|COPYING|NOTICE)", re.I | re.ASCII)


class Invalid(ValueError):
    """Only fixed, path-free diagnostics may reach the report."""


def snapshot(path, limit):
    if not stat.S_ISREG(path.lstat().st_mode):
        raise Invalid("expected a regular file")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise Invalid("file size limit exceeded")
    return data


def parse(data):
    try:
        return tomllib.loads(data.decode("utf-8"))
    except (ValueError, RecursionError, OverflowError):
        raise Invalid("invalid TOML") from None


def relative(path):
    if (not isinstance(path, str) or len(path) > 1024 or path.count("/") > 64 or not path.isprintable()
            or "\\" in path or ":" in path or any(p in ("", ".", "..") for p in path.split("/"))):
        raise Invalid("unsafe or unsupported path")
    return path


def members(data, root):
    # Bound inflation before interpreting any tar size or extension. Walk physical
    # headers so sparse maps, links and recursive extensions never get expanded.
    decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
    raw = decoder.decompress(data, MAX_TAR + 1)
    if len(raw) > MAX_TAR or not decoder.eof or decoder.unused_data:
        raise Invalid("oversized or invalid gzip stream")
    files = {}
    seen = set()
    offset = 0
    long_name = None
    for _ in range(MAX_HEADERS):
        block = raw[offset:offset + 512]
        if block == bytes(512):
            if (long_name is not None or len(raw) % 512 or len(raw) - offset < 1024
                    or raw.count(b"\0", offset) != len(raw) - offset):
                raise Invalid("invalid tar ending")
            for name in seen:
                parent = name
                while "/" in parent:
                    parent = parent.rsplit("/", 1)[0]
                    if parent[len(root) + 1:] in files:
                        raise Invalid("file used as directory")
            return files
        info = tarfile.TarInfo.frombuf(block, "utf-8", "strict")
        start = offset + 512
        end = start + info.size
        offset = (end + 511) // 512 * 512
        if info.size < 0 or offset > len(raw):
            raise Invalid("invalid member size")
        if info.type == tarfile.GNUTYPE_LONGNAME:
            if long_name is not None or not 1 <= info.size <= 4096 or raw[end - 1]:
                raise Invalid("invalid long name")
            long_name = raw[start:end - 1].decode("utf-8")
            continue
        name = info.name if long_name is None else long_name
        long_name = None
        if info.isdir():
            name = name.removesuffix("/")
            if info.size:
                raise Invalid("nonempty directory")
        elif info.type not in (tarfile.REGTYPE, tarfile.AREGTYPE):
            raise Invalid("unsupported tar member")
        if name in seen or relative(name).split("/", 1)[0] != root:
            raise Invalid("duplicate member or wrong archive root")
        seen.add(name)
        if not info.isdir():
            if name == root or name.endswith("/"):
                raise Invalid("invalid file path")
            files[name[len(root) + 1:]] = memoryview(raw)[start:end]
    raise Invalid("too many tar headers")


def inspect(data, name, version):
    return inspect_files(members(data, f"{name}-{version}"), name, version)


def inspect_files(files, name, version):
    manifest = files.get("Cargo.toml")
    if manifest is None or len(manifest) > MAX_MANIFEST:
        raise Invalid("missing or oversized Cargo.toml")
    package = parse(bytes(manifest)).get("package")
    if (not isinstance(package, dict) or package.get("name") != name
            or package.get("version") != version):
        raise Invalid("manifest identity mismatch")

    gaps = []
    license_id = package.get("license")
    if "license" in package:
        if not isinstance(license_id, str) or len(license_id) > 512:
            raise Invalid("unsupported license metadata")
        # A slash can introduce a private path even after an SPDX operator.
        if (license_id not in ("MIT/Apache-2.0", "Apache-2.0/MIT")
                and not re.fullmatch(r"[A-Za-z0-9(][A-Za-z0-9.+() -]*", license_id.strip())):
            raise Invalid("unsupported license metadata")
    declared = None
    if "license-file" in package and "license_file" in package:
        raise Invalid("ambiguous license file")
    if "license-file" in package or "license_file" in package:
        declared = package.get("license-file", package.get("license_file"))
        if isinstance(declared, str):
            declared = declared.removeprefix("./")
        declared = relative(declared)
        if declared not in files:
            gaps.append("declared license file missing")
    if not license_id and not declared:
        gaps.append("no license metadata")

    candidates = []
    for path, content in sorted(files.items()):
        if path == declared or CANDIDATE.match(path.rsplit("/", 1)[-1]):
            if len(candidates) >= 128:
                raise Invalid("too many candidates")
            candidates.append({"path": path, "bytes": len(content),
                               "sha256": hashlib.sha256(content).hexdigest()})
            if not content:
                gaps.append("empty candidate")
    if not candidates:
        gaps.append("no candidate files")
    return {"status": "verified", "metadata": {"license": license_id, "license-file": declared},
            "candidates": candidates, "gaps": sorted(set(gaps))}


def notice_bytes(data, package, candidate_sha256):
    """Return one UTF-8 notice unchanged for private review, never in the JSON report.

    Supply immutable crate bytes, the independently selected Cargo.lock package
    and a candidate digest from the archive report. No files are extracted.
    """
    if not isinstance(package, dict) or package.get("source") != REGISTRY:
        raise Invalid("expected a locked crates.io package")
    name, version = package.get("name"), package.get("version")
    check_identity(name, version)
    if not isinstance(data, bytes) or len(data) > MAX_ARCHIVE:
        raise Invalid("expected bounded archive bytes")
    if hashlib.sha256(data).hexdigest() != package.get("checksum"):
        raise Invalid("archive checksum mismatch")
    if not isinstance(candidate_sha256, str) or not re.fullmatch("[0-9a-f]{64}", candidate_sha256):
        raise Invalid("invalid candidate digest")
    try:
        files = members(data, f"{name}-{version}")
        report = inspect_files(files, name, version)
    except (ValueError, tarfile.TarError, zlib.error, OverflowError):
        raise Invalid("invalid notice archive") from None
    if report["gaps"]:
        raise Invalid("incomplete notice evidence")
    matches = [item for item in report["candidates"] if item["sha256"] == candidate_sha256]
    if len(matches) != 1:
        raise Invalid("expected one matching notice candidate")
    if matches[0]["bytes"] > MAX_NOTICE:
        raise Invalid("notice size limit exceeded")
    content = bytes(files[matches[0]["path"]])
    try:
        text = content.decode("utf-8")
    except UnicodeDecodeError:
        raise Invalid("notice is not UTF-8") from None
    if not text.strip() or "\x00" in text:
        raise Invalid("expected nonblank notice text")
    return content


def check_identity(name, version):
    if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", name)
            or not isinstance(version, str) or len(version) > 128 or not VERSION.fullmatch(version)):
        raise Invalid("invalid lock identity")


def inventory(lock, directory):
    if not directory.is_dir():
        raise Invalid("archive directory unavailable")
    document = parse(snapshot(lock, 4 * MIB))
    packages = document.get("package")
    if (type(document.get("version")) is not int or document["version"] not in (3, 4)
            or not isinstance(packages, list) or not 1 <= len(packages) <= 10000):
        raise Invalid("expected a Cargo.lock v3 or v4 with 1 to 10000 packages")

    rows = []
    candidate_count = 0
    seen = set()
    for package in packages:
        if not isinstance(package, dict):
            raise Invalid("invalid lock package")
        name, version = package.get("name"), package.get("version")
        source = package.get("source")
        check_identity(name, version)
        if source is not None and (not isinstance(source, str) or not source.strip()):
            raise Invalid("invalid lock identity")
        identity = name, version, source
        if identity in seen:
            raise Invalid("duplicate lock identity")
        seen.add(identity)
        row = {"name": name, "version": version}
        rows.append(row)
        if source != REGISTRY:
            row.update(status="unsupported", source="local" if source is None else "other")
            continue
        row["source"] = REGISTRY
        checksum = package.get("checksum")
        if not isinstance(checksum, str) or not re.fullmatch(r"[0-9a-f]{64}", checksum):
            row.update(status="invalid", reason="missing or invalid lock checksum")
            continue
        row["expected_sha256"] = checksum
        try:
            data = snapshot(directory / f"{name}-{version}.crate", MAX_ARCHIVE)
            row["archive_sha256"] = hashlib.sha256(data).hexdigest()
            if row["archive_sha256"] != checksum:
                raise Invalid("checksum mismatch")
            row.update(inspect(data, name, version))
        except FileNotFoundError:
            row.update(status="missing")
        except Invalid as error:
            row.update(status="invalid", reason=str(error))
        except (OSError, ValueError, tarfile.TarError, zlib.error, OverflowError):
            row.update(status="invalid", reason="unreadable or malformed archive")
        candidate_count += len(row.get("candidates", []))
        if candidate_count > 20000:
            raise Invalid("report candidate limit exceeded")
    return sorted(rows, key=lambda row: (row["name"], row["version"], row["source"]))


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Print JSON. Exit 0 for verified archives without inventory gaps, "
               "1 for gaps or unverified packages, 2 for invalid inputs. "
               "Only Cargo.lock v3/v4 and regular gzip tar files are supported.")
    parser.add_argument("lock", type=Path, help="explicit Cargo.lock")
    parser.add_argument("directory", type=Path, help="local directory of NAME-VERSION.crate files")
    args = parser.parse_args(argv)
    try:
        rows = inventory(args.lock, args.directory)
    except Invalid as error:
        parser.error(str(error))
    except OSError:
        parser.error("cannot read inputs")
    print(json.dumps({
        "scope": "Locked source evidence only. Linkage and legal clearance require separate review.",
        "packages": rows,
    }, indent=2, sort_keys=True))
    return int(any(row["status"] != "verified" or row["gaps"] for row in rows))


if __name__ == "__main__":
    raise SystemExit(main())
