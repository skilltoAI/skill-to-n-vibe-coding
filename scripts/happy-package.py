"""Compute the managed Happy release fingerprint from an approved package."""
import hashlib
import sys
import os
from pathlib import Path

root = Path(sys.argv[1])
if not root.is_dir():
    sys.exit("Missing package")
digest = hashlib.sha256()
for path in [root, *sorted(root.rglob("*"), key=lambda p: p.relative_to(root).as_posix().encode())]:
    if sys.platform == "darwin" and path.is_symlink() and path != root:
        target = os.readlink(path)
        if os.path.isabs(target) or not path.resolve(strict=True).is_relative_to(root.resolve()):
            sys.exit("Unsafe bundle link")
        digest.update(b"\xfflink\0" + path.relative_to(root).as_posix().encode() + bytes(1))
        digest.update(hashlib.sha256(target.encode()).digest())
        continue
    if path.is_symlink() or getattr(path.lstat(), "st_file_attributes", 0) & 0x400:
        sys.exit("Links are not supported")
    if path.is_dir():
        continue
    if not path.is_file():
        sys.exit("Invalid file type")
    digest.update(path.relative_to(root).as_posix().encode() + bytes(1))
    with path.open("rb") as stream:
        digest.update(hashlib.file_digest(stream, "sha256").digest())
print(digest.hexdigest())
