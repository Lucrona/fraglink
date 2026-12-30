#!/usr/bin/env python3
"""Move working-tree changes from the coding job to the publishing job.

Run as a script, this packages the changes against BASE_SHA into
$RUNNER_TEMP/claude-changes. publish.py imports the same checks and applies
them again, because it must not rely on anything the coding job did.

The package is manifest.json plus one numbered file per changed file, so
repository paths never become artifact file names.
"""
import json, os, re, shutil, stat, subprocess

FILE_MODES = ("100644", "100755")
TOKEN_PATTERNS = [
    r"sk-ant-[A-Za-z0-9_-]{20,}",
    r"gh[pousr]_[A-Za-z0-9]{30,}",
    r"github_pat_[A-Za-z0-9_]{30,}",
    r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |ENCRYPTED )?PRIVATE KEY-----",
]

def git_bytes(*args, env=None, data=None):
    p = subprocess.run(["git", "-c", "core.hooksPath=/dev/null", *args],
                       input=data, capture_output=True, env=env)
    if p.returncode:
        raise SystemExit((p.stderr or p.stdout).decode("utf-8", errors="replace"))
    return p.stdout

def git(*args, env=None):
    return git_bytes(*args, env=env).decode("utf-8", errors="replace")

def base_index(base, name):
    """Return an environment using a private index that starts at the base commit."""
    env = dict(os.environ)
    env["GIT_INDEX_FILE"] = os.path.join(os.environ["RUNNER_TEMP"], name)
    git("read-tree", base, env=env)
    return env

def staged(base, env):
    """List (path, old mode, new mode, new object) for the index against base."""
    fields = git_bytes("diff", "--cached", "--raw", "--no-renames", "--no-abbrev", "-z", base, env=env).split(b"\0")
    entries = []
    for meta, raw_path in zip(fields[0::2], fields[1::2]):
        old_mode, new_mode, _, new_sha, _ = meta.decode("ascii").lstrip(":").split(" ")
        try:
            path = raw_path.decode("utf-8")
        except UnicodeDecodeError:
            raise SystemExit(f"Refusing a file name that is not UTF-8: {raw_path!r}")
        entries.append((path, old_mode, new_mode, new_sha))
    return entries

def check_path(path):
    """Refuse anything but a plain relative path outside protected locations."""
    if not isinstance(path, str) or not path or "\\" in path or ":" in path or any(ord(c) < 32 for c in path):
        raise SystemExit(f"Refusing an unsafe path: {path!r}")
    parts = path.split("/")
    # A trailing dot or space is dropped by Windows, which would alias another name.
    if any(not part or part.endswith((".", " ")) for part in parts):
        raise SystemExit(f"Refusing an unsafe path: {path!r}")
    folded = [part.casefold() for part in parts]
    if ".git" in folded or ".github" in folded:
        raise SystemExit(f"Refusing to publish a change to Git or GitHub automation: {path}")
    name = folded[-1]
    if name == ".env" or (name.startswith(".env.") and name not in (".env.example", ".env.sample")):
        raise SystemExit(f"Refusing to publish an environment file: {path}")

def check_modes(path, old_mode, new_mode):
    # 000000 means the file does not exist on that side.
    for mode in (old_mode, new_mode):
        if mode != "000000" and mode not in FILE_MODES:
            raise SystemExit(f"Refusing a symlink, submodule or special file: {path}")

def known_secrets():
    return [s for s in (os.environ.get("CLAUDE_TOKEN", ""), os.environ.get("GH_TOKEN", "")) if s]

def has_secret(text):
    return any(s in text for s in known_secrets()) or any(re.search(p, text) for p in TOKEN_PATTERNS)

def scan(base, env, summary, testing):
    if has_secret(summary + "\n" + testing):
        raise SystemExit("Refusing to publish: Claude's summary may contain a secret.")
    entries = staged(base, env)
    for path, _, new_mode, new_sha in entries:
        if has_secret(path):
            raise SystemExit("Refusing to publish: a file name may contain a secret.")
        if new_mode != "000000":
            # Check complete contents, including files treated as binary by git.
            content = git("cat-file", "blob", new_sha, env=env)
            if any(s in content for s in known_secrets()):
                raise SystemExit(f"Refusing to publish: changes in {path} may contain a secret.")
    # --text stops attributes or binary detection from hiding added lines.
    diff = git("diff", "--cached", "--text", "--no-ext-diff", "--no-textconv", "--unified=0", base, env=env)
    added = "\n".join(line for line in diff.split("\n") if line.startswith("+") and not line.startswith("+++"))
    if has_secret(added):
        raise SystemExit("Refusing to publish: the changes may contain a secret.")

def export():
    base = os.environ["BASE_SHA"]
    out = os.path.join(os.environ["RUNNER_TEMP"], "claude-changes")
    result = json.loads(os.environ.get("CLAUDE_RESULT") or "{}")
    summary = (result.get("summary") or "").strip()
    testing = (result.get("testing") or "").strip()

    # Compare the working tree with the starting commit, even if Claude committed locally.
    env = base_index(base, "claude-export-index")
    git("add", "-A", "--", ".", env=env)
    for path, old_mode, _, _ in staged(base, env):
        if old_mode == "000000" and (path == "sim-export" or path.startswith(("sim-export/", "sim-export."))):
            git("rm", "--cached", "-q", "--", path, env=env)

    entries = staged(base, env)
    for path, old_mode, new_mode, _ in entries:
        check_path(path)
        check_modes(path, old_mode, new_mode)
    # The artifact of a public repository can be downloaded, so scan before uploading.
    scan(base, env, summary, testing)

    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    manifest = {"summary": summary, "testing": testing, "files": [], "deleted": []}
    for path, _, new_mode, new_sha in entries:
        if new_mode == "000000":
            manifest["deleted"].append(path)
            continue
        blob = str(len(manifest["files"]))
        with open(os.path.join(out, blob), "wb") as f:
            f.write(git_bytes("cat-file", "blob", new_sha, env=env))
        manifest["files"].append({"path": path, "mode": new_mode, "blob": blob})
    with open(os.path.join(out, "manifest.json"), "w") as f:
        json.dump(manifest, f)
    print(f"Packaged {len(manifest['files'])} changed and {len(manifest['deleted'])} deleted files")

def read_regular(path):
    if not stat.S_ISREG(os.lstat(path).st_mode):
        raise SystemExit("Refusing a package entry that is not a regular file.")
    with open(path, "rb") as f:
        return f.read()

def apply(directory, base):
    """Stage a package on top of base without writing any of it to the working tree.

    Returns the index environment, the summary and the testing notes.
    """
    if os.path.islink(directory):
        raise SystemExit("Refusing a linked package directory.")
    manifest = json.loads(read_regular(os.path.join(directory, "manifest.json")))
    summary, testing = manifest["summary"], manifest["testing"]
    files, deleted = manifest["files"], manifest["deleted"]
    if not (isinstance(summary, str) and isinstance(testing, str)
            and isinstance(files, list) and isinstance(deleted, list)):
        raise SystemExit("Invalid change package.")

    paths = deleted + [entry["path"] for entry in files]
    for path in paths:
        check_path(path)
    if len(set(paths)) != len(paths):
        raise SystemExit("Invalid change package: a path is listed twice.")

    env = base_index(base, "claude-index")
    # Deletions go first so that a file can become a directory, and the reverse.
    for path in deleted:
        git("update-index", "--force-remove", "--", path, env=env)
    for entry in files:
        if entry["mode"] not in FILE_MODES or not re.fullmatch(r"[0-9]+", entry["blob"]):
            raise SystemExit("Invalid change package.")
        content = read_regular(os.path.join(directory, entry["blob"]))
        sha = git_bytes("hash-object", "-w", "--no-filters", "--stdin", env=env, data=content).decode().strip()
        git("update-index", "--add", "--cacheinfo", f"{entry['mode']},{sha},{entry['path']}", env=env)

    # The result must change exactly what the package lists, with ordinary files only.
    entries = staged(base, env)
    for path, old_mode, new_mode, _ in entries:
        check_modes(path, old_mode, new_mode)
    if sorted(path for path, _, _, _ in entries) != sorted(paths):
        raise SystemExit("Invalid change package: it does not match the base commit.")
    return env, summary.strip(), testing.strip()

if __name__ == "__main__":
    export()
