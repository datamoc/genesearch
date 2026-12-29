"""Shared SHA-256 file hashing helper for repository scripts."""
import hashlib
from pathlib import Path


def sha256(path) -> str:
    """Return the lowercase hex SHA-256 digest of a file, streamed in 1 MiB chunks."""
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()
