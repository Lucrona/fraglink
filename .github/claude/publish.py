#!/usr/bin/env python3
import json, os, re, subprocess
from urllib.parse import quote

repo = os.environ["GITHUB_REPOSITORY"]
branch = os.environ["WORK_BRANCH"]
base = os.environ["BASE_SHA"]
issue = os.environ["ISSUE_NUMBER"]
existing = os.environ.get("EXISTING_PR", "")
tmp = os.environ["RUNNER_TEMP"]

def git(*args, env=None):
    p = subprocess.run(["git", "-c", "core.hooksPath=/dev/null", *args],
                       text=True, capture_output=True, env=env, errors="replace")
    if p.returncode:
        raise SystemExit(p.stderr or p.stdout)
    return p.stdout

def gh(*args):
    p = subprocess.run(["gh", *args], text=True, capture_output=True)
    if p.returncode:
        raise SystemExit(p.stderr or p.stdout)
    return p.stdout.strip()

def comment(n, body):
    path = os.path.join(tmp, "claude-comment.md")
    with open(path, "w") as f:
        f.write(body)
    gh("api", f"repos/{repo}/issues/{n}/comments", "-F", f"body=@{path}")

if not re.fullmatch(r"claude/issue-\d+-\d+-\d+", branch):
    raise SystemExit("Refusing to publish to a branch outside this pipeline.")

result = json.loads(os.environ.get("CLAUDE_RESULT") or "{}")
summary = (result.get("summary") or "").strip()
testing = (result.get("testing") or "").strip()

# Compare the working tree with the starting commit, even if Claude committed locally.
env = dict(os.environ)
env["GIT_INDEX_FILE"] = os.path.join(tmp, "claude-index")
git("read-tree", base, env=env)
git("add", "-A", "--", ".", env=env)

def names():
    return [p for p in git("diff", "--cached", "--no-renames", "--name-only", "-z", base, env=env).split("\0") if p]

tracked_before = set(git("ls-tree", "-r", "--name-only", "-z", base).split("\0"))
for p in names():
    if p not in tracked_before and (p == "sim-export" or p.startswith("sim-export/") or p.startswith("sim-export.")):
        git("rm", "--cached", "-q", "--", p, env=env)
changed = names()

secrets = [s for s in (os.environ.get("CLAUDE_TOKEN", ""), os.environ.get("GH_TOKEN", "")) if s]
patterns = [
    r"sk-ant-[A-Za-z0-9_-]{20,}",
    r"gh[pousr]_[A-Za-z0-9]{30,}",
    r"github_pat_[A-Za-z0-9_]{30,}",
    r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |ENCRYPTED )?PRIVATE KEY-----",
]

def has_secret(text):
    return any(s in text for s in secrets) or any(re.search(p, text) for p in patterns)

if has_secret(summary + "\n" + testing):
    raise SystemExit("Refusing to publish: Claude's summary may contain a secret.")

run_url = f"{os.environ['GITHUB_SERVER_URL']}/{repo}/actions/runs/{os.environ['GITHUB_RUN_ID']}"

if not changed:
    comment(existing or issue, "Claude Code finished without changing any files." +
            (f"\n\n{summary}" if summary else "") + f"\n\n[Workflow run]({run_url})")
    raise SystemExit("No changes were produced.")

for p in changed:
    if p.startswith(".github/"):
        raise SystemExit(f"Refusing to publish a change to GitHub automation: {p}")
    name = os.path.basename(p)
    if name == ".env" or (name.startswith(".env.") and name not in (".env.example", ".env.sample")):
        raise SystemExit(f"Refusing to publish an environment file: {p}")

    # Check complete contents, including files treated as binary by git.
    blob = subprocess.run(["git", "cat-file", "-p", f":{p}"], capture_output=True, env=env)
    if blob.returncode == 0:
        content = blob.stdout.decode("utf-8", errors="replace")
        if any(s in content for s in secrets):
            raise SystemExit(f"Refusing to publish: changes in {p} may contain a secret.")

diff = git("diff", "--cached", "--no-ext-diff", "--no-textconv", "--unified=0", base, env=env)
added = "\n".join(line for line in diff.splitlines() if line.startswith("+") and not line.startswith("+++"))
if has_secret(added):
    raise SystemExit("Refusing to publish: the changes may contain a secret.")

tree = git("write-tree", env=env).strip()
issue_data = json.loads(gh("api", f"repos/{repo}/issues/{issue}"))
title = " ".join(issue_data["title"].split())[:200] or f"Implement issue #{issue}"

cenv = dict(os.environ)
cenv.update({
    "GIT_AUTHOR_NAME": "github-actions[bot]",
    "GIT_AUTHOR_EMAIL": "41898282+github-actions[bot]@users.noreply.github.com",
    "GIT_COMMITTER_NAME": "github-actions[bot]",
    "GIT_COMMITTER_EMAIL": "41898282+github-actions[bot]@users.noreply.github.com",
})
commit = git("commit-tree", tree, "-p", base, "-m", f"{title} (#{issue})", env=cenv).strip()

git("-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential",
    "push", "origin", f"{commit}:refs/heads/{branch}")

details = summary or "Changes:\n" + "\n".join(f"- {p}" for p in changed)
if testing:
    details += f"\n\n## Testing\n{testing}"
ci_url = f"{os.environ['GITHUB_SERVER_URL']}/{repo}/actions/workflows/ci.yml?query=branch%3A{quote(branch, safe='')}"
details += f"\n\n[Claude Code run]({run_url}) · [CI runs for this branch]({ci_url})"
body_path = os.path.join(tmp, "claude-pr.md")

if existing:
    comment(existing, "## Follow-up changes\n\n" + details)
    pr_url = f"{os.environ['GITHUB_SERVER_URL']}/{repo}/pull/{existing}"
else:
    with open(body_path, "w") as f:
        f.write(f"Closes #{issue}\n\n## Changes and fixes\n\n{details}\n")
    pr_url = gh("pr", "create", "--repo", repo, "--base", "main", "--head", branch,
                "--title", title, "--body-file", body_path)

print(f"Pull request: {pr_url}")
with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
    f.write(f"Pull request: {pr_url}\n")

# PRs created with GITHUB_TOKEN need approval before their pull_request workflows run.
# workflow_dispatch starts CI immediately and reports checks on this commit.
gh("workflow", "run", "ci.yml", "--repo", repo, "--ref", branch)
if not existing:
    comment(issue, f"Claude Code opened {pr_url} for review.")
