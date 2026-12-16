"""Read the old volume without following links. Run only in the isolated
scanner or initializer. The driver excludes every other volume user.
"""

import errno
import hashlib
import os
import shutil
import stat
import sys

TREES = (("work", "/luna-work"), ("home", "/luna-seed/home"),
         ("luna/accounts", "/luna-seed/luna/accounts"))


def entries(root):
    # The account tree has one ancestor under guest control.
    for path in (os.path.dirname(root), root):
        if not stat.S_ISDIR(os.lstat(path).st_mode):
            raise ValueError(f"unsafe source directory {ascii(path)}")
    with os.scandir(root) as children:
        for item in children:
            info = item.stat(follow_symlinks=False)
            yield item.path, info
            if stat.S_ISDIR(info.st_mode):
                yield from entries(item.path)


def scan():
    warnings, links = [[], []], {}
    counts = [0, 0]
    for name, _ in TREES:
        for path, info in entries("/luna-old/" + name):
            mode = info.st_mode
            if stat.S_ISSOCK(mode) or stat.S_ISFIFO(mode):
                group = 1
                warning = "Skipping runtime socket or FIFO"
            elif stat.S_ISREG(mode) or stat.S_ISLNK(mode):
                if info.st_nlink == 1 or links.setdefault((info.st_dev, info.st_ino), name) == name:
                    continue
                group = 0
                warning = "Splitting a hard link across trees at"
            elif stat.S_ISDIR(mode):
                continue
            else:
                raise ValueError(f"special file {ascii(path)}")
            # Escape control characters and bound what crosses to Settings.
            counts[group] += 1
            if len(warnings[group]) < 20:
                warnings[group].append(f"{warning} {ascii(path[10:])[:200]}.")
    # Keep volatile runtime paths out of the copy confirmation line.
    for lines, count in zip(warnings, counts):
        lines.sort()
        if count > len(lines):
            lines.append(f"{count - len(lines)} more paths.")
    return "\n".join(" ".join(lines) for lines in warnings)


def copy_tree(src, dst):
    # No merge with a partial copy. Links in an interrupted destination
    # are removed as links, including links to the read-only source.
    with os.scandir(dst) as children:
        for item in children:
            if item.is_dir(follow_symlinks=False):
                shutil.rmtree(item.path)
            else:
                os.unlink(item.path)
    links = {}
    directories = []
    for path, info in entries(src):
        target = dst + path[len(src):]
        key = (info.st_dev, info.st_ino)
        mode = info.st_mode
        if stat.S_ISFIFO(mode) or stat.S_ISSOCK(mode):
            continue
        if stat.S_ISDIR(mode):
            os.mkdir(target)
            directories.append((target, info))
            continue
        elif key in links:
            try:
                os.link(links[key], target, follow_symlinks=False)
                continue
            except PermissionError as error:
                # protected_hardlinks can reject the already chowned link.
                if error.errno != errno.EPERM or not stat.S_ISLNK(mode):
                    raise
                os.symlink(os.readlink(path), target)
        elif stat.S_ISLNK(mode):
            os.symlink(os.readlink(path), target)
        elif stat.S_ISREG(mode):
            shutil.copyfile(path, target, follow_symlinks=False)
        else:
            raise ValueError(f"special file {ascii(path)}")
        if info.st_nlink > 1:
            links[key] = target
        # The initializer has DAC_OVERRIDE for traversal but no FOWNER.
        if not stat.S_ISLNK(mode):
            os.chmod(target, stat.S_IMODE(mode))
            os.utime(target, ns=(info.st_atime_ns, info.st_mtime_ns))
        os.chown(target, 1000, 1000, follow_symlinks=False)
    # Children change their parent's mtime. Restore directories bottom
    # up while the initializer still owns them, including the tree root.
    for target, info in reversed(directories):
        os.chmod(target, stat.S_IMODE(info.st_mode))
        os.utime(target, ns=(info.st_atime_ns, info.st_mtime_ns))
        os.chown(target, 1000, 1000)
    root = os.lstat(src)
    os.chown(dst, 0, 0)
    os.utime(dst, ns=(root.st_atime_ns, root.st_mtime_ns))
    os.chown(dst, 1000, 1000)


def verify(src, dst, accounts):
    if os.lstat(src).st_mtime_ns != os.lstat(dst).st_mtime_ns:
        raise ValueError(f"copy verification failed at {ascii(src)}")
    count = 0
    for path, info in entries(src):
        if stat.S_ISFIFO(info.st_mode) or stat.S_ISSOCK(info.st_mode):
            continue
        target = dst + path[len(src):]
        other = os.lstat(target)
        ok = stat.S_IFMT(info.st_mode) == stat.S_IFMT(other.st_mode)
        if ok and stat.S_ISREG(info.st_mode):
            ok = info.st_size == other.st_size
            if ok and accounts:
                with open(path, "rb") as left, open(target, "rb") as right:
                    ok = hashlib.file_digest(left, "sha256").digest() == hashlib.file_digest(right, "sha256").digest()
        elif ok and stat.S_ISDIR(info.st_mode):
            ok = info.st_mtime_ns == other.st_mtime_ns
        elif ok and stat.S_ISLNK(info.st_mode):
            ok = os.readlink(path) == os.readlink(target)
        if not ok:
            raise ValueError(f"copy verification failed at {ascii(path)}")
        count += 1
    if sum(1 for _ in entries(dst)) != count:
        raise ValueError("copy entry count changed")


if __name__ == "__main__":
    try:
        notices = scan()
        if sys.argv[1:] == ["scan"]:
            print("Checked", notices)
        elif sys.argv[1:] == ["copy"]:
            for tree, destination in TREES:
                source = "/luna-old/" + tree
                copy_tree(source, destination)
                verify(source, destination, tree == "luna/accounts")
        else:
            sys.exit(1)
    except (OSError, ValueError, RecursionError) as error:
        print("Cannot copy " + ascii(str(error))[:500])
        sys.exit(0 if sys.argv[1:] == ["scan"] else 1)
