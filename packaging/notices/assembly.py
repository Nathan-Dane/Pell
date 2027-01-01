"""Prepare explicitly selected crates.io notices in memory for private review."""

from dataclasses import dataclass, field
import hashlib
from pathlib import Path
import re
import sys

import archives

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import stage


@dataclass(frozen=True)
class Review:
    executable_sha256: str
    notice_sha256: str
    content: bytes = field(repr=False)


def _digest(value):
    if not isinstance(value, str) or not re.fullmatch("[0-9a-f]{64}", value):
        raise archives.Invalid("expected a lowercase SHA-256")
    return value


def _inventory_rows(report, executable_sha256):
    if not isinstance(report, dict) or report.get("reported_artifact_sha256") != executable_sha256:
        raise archives.Invalid("inventory executable mismatch")
    rows = report.get("registry_inputs")
    if not isinstance(rows, list):
        raise archives.Invalid("expected registry inputs")
    indexed = {}
    for row in rows:
        if not isinstance(row, dict) or row.get("source") != archives.REGISTRY:
            raise archives.Invalid("invalid registry input")
        name, version = row.get("name"), row.get("version")
        archives.check_identity(name, version)
        if row.get("package_id") != f"{archives.REGISTRY}#{name}@{version}":
            raise archives.Invalid("inconsistent inventory identity")
        if (name, version) in indexed:
            raise archives.Invalid("duplicate inventory identity")
        indexed[name, version] = row
    return indexed


def _check_selection(row, checksum, candidate):
    if row is None or row.get("locked_checksum") != checksum:
        raise archives.Invalid("selected archive absent or stale in inventory")
    evidence = row.get("archive_evidence")
    if not isinstance(evidence, dict) or evidence.get("status") != "matched":
        raise archives.Invalid("expected matched archive evidence")
    hashes = evidence.get("candidate_sha256")
    if not isinstance(hashes, list) or len({_digest(h) for h in hashes}) != len(hashes):
        raise archives.Invalid("invalid inventory candidates")
    if candidate not in hashes:
        raise archives.Invalid("selected notice absent from inventory")


def assemble(executable_sha256, selections, snapshots, *, inventory=None):
    """Join ordered (lock package, candidate SHA-256) pairs using crate bytes by checksum.

    The caller supplies the executable digest and chooses the entries and order.
    An optional inventory from match_archives checks membership of those
    selections only. Unselected rows and report gaps still need separate review.
    Review the text and both digests together before use. This does not establish
    build provenance, coverage, privacy or license clearance.
    """
    _digest(executable_sha256)
    if not isinstance(selections, (list, tuple)) or not selections or not isinstance(snapshots, dict):
        raise archives.Invalid("expected notice selections and archive snapshots")

    rows = None if inventory is None else _inventory_rows(inventory, executable_sha256)
    pins = {}
    seen = set()
    output = bytearray()
    for selection in selections:
        if not isinstance(selection, (tuple, list)) or len(selection) != 2:
            raise archives.Invalid("expected a package and candidate digest")
        package, candidate = selection
        if not isinstance(package, dict) or package.get("source") != archives.REGISTRY:
            raise archives.Invalid("expected a locked crates.io package")
        name, version = package.get("name"), package.get("version")
        archives.check_identity(name, version)
        checksum = _digest(package.get("checksum"))
        if pins.setdefault((name, version), checksum) != checksum:
            raise archives.Invalid("conflicting archive pins")
        key = (name, version, _digest(candidate))
        if key in seen:
            raise archives.Invalid("duplicate notice selection")
        seen.add(key)
        if rows is not None:
            _check_selection(rows.get((name, version)), checksum, candidate)
        if checksum not in snapshots:
            raise archives.Invalid("missing selected archive")
        content = archives.notice_bytes(snapshots[checksum], package, candidate)
        header = f"{name} {version}\n\n".encode("ascii")
        if output:
            header = b"\n\n" + header
        if len(output) + len(header) + len(content) > stage.MAX_REVIEWED_NOTICES:
            raise archives.Invalid("combined notices exceed size limit")
        output.extend(header)
        output.extend(content)

    return Review(executable_sha256, hashlib.sha256(output).hexdigest(), bytes(output))
