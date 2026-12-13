"""Run once over an SSH exec channel. All user data travels on stdin, not in shell arguments."""

import concurrent.futures
import fcntl
import hashlib
import json
import os
from pathlib import Path
import stat
import sys
import tempfile


source = sys.stdin.buffer


def stamp(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    if not stat.S_ISREG(info.st_mode):
        raise ValueError(f"Not a regular file: {path}")
    return info.st_size, info.st_ino, info.st_ctime_ns


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(262144), b""):
            result.update(chunk)
    return result.hexdigest()


def install(path, remaining):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as pending:
        try:
            while remaining:
                chunk = source.read(min(remaining, 262144))
                if not chunk:
                    raise EOFError(f"Transfer interrupted: {path}")
                pending.write(chunk)
                remaining -= len(chunk)
            pending.close()
            os.chmod(pending.name, 0o644)
            os.replace(pending.name, path)
        finally:
            if os.path.exists(pending.name):
                os.unlink(pending.name)


def deploy():
    destination, files = json.loads(source.readline())
    root = Path(destination).resolve()
    root.mkdir(parents=True, exist_ok=True)
    # Serialize publishers without leaving a lock file in the public directory.
    directory = os.open(root, os.O_DIRECTORY)
    fcntl.flock(directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
    os.chdir(root)
    paths = [Path(name) for name, _ in files]
    parents = {parent for path in paths for parent in path.parents}
    if any(parent.is_symlink() for parent in parents):
        raise ValueError("A remote subfolder is a symbolic link.")
    previous = [stamp(path) for path in paths]
    same_size = [info is not None and info[0] == size for info, (_, size) in zip(previous, files)]
    print("".join("1" if match else "0" for match in same_size), flush=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=min(4, os.cpu_count() or 1)) as pool:
        for checksum in pool.map(digest, (p for p, match in zip(paths, same_size) if match)):
            print(checksum)
    sys.stdout.flush()

    # The client sends changed files back-to-back in index order, Manifest last.
    changed = source.readline().rstrip(b"\n")
    if len(changed) != len(files):
        raise EOFError("Missing upload plan")
    for index, path in enumerate(paths):
        if stamp(path) != previous[index]:
            raise ValueError(f"Remote file changed during deploy: {path}")
        if changed[index] == ord("1"):
            install(path, files[index][1])
    print("OK", flush=True)


try:
    deploy()
except Exception as error:
    print("ERROR " + str(error).replace("\n", " "), flush=True)
    sys.exit(1)
