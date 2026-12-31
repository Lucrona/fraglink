#!/usr/bin/env python3
import json, os, re, subprocess
from urllib.parse import quote

from changes import apply, git, scan, staged

repo = os.environ["GITHUB_REPOSITORY"]
branch = os.environ["WORK_BRANCH"]
base = os.environ["BASE_SHA"]
issue = os.environ["ISSUE_NUMBER"]
existing = os.environ.get("EXISTING_PR", "")
tmp = os.environ["RUNNER_TEMP"]
auth = ["-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential"]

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

def verify_target():
    """Check the coding job's outputs against the event and the GitHub API."""
    match = re.fullmatch(r"claude/issue-(\d+)-(\d+)-(\d+)", branch)
    if not match or match.group(1) != issue:
        raise SystemExit("Refusing to publish to a branch outside this pipeline.")
    if not re.fullmatch(r"[0-9a-f]{40}", base):
        raise SystemExit("Refusing to publish: invalid base commit.")
    with open(os.environ["GITHUB_EVENT_PATH"]) as f:
        trigger = json.load(f)["issue"]
    on_pr = "pull_request" in trigger
    if str(trigger["number"]) != (existing if on_pr else issue):
        raise SystemExit("Refusing to publish: the target does not match the triggering event.")

    if existing:
        if not re.fullmatch(r"\d+", existing):
            raise SystemExit("Refusing to publish: invalid pull request number.")
        pr = json.loads(gh("api", f"repos/{repo}/pulls/{existing}"))
        head_repo = pr["head"].get("repo") or {}
        if (pr["state"] != "open" or head_repo.get("full_name") != repo or pr["base"]["ref"] != "main"
                or pr["user"]["login"] != "github-actions[bot]" or pr["head"]["ref"] != branch):
            raise SystemExit("Refusing to publish: not an open pull request created by this pipeline.")
        # Fetch the pull request head, which is the commit the changes build on.
        git(*auth, "fetch", "origin", f"refs/heads/{branch}")
        if git("rev-parse", "FETCH_HEAD").strip() != base:
            raise SystemExit("Refusing to publish: the pull request branch changed during the run.")
    else:
        # A new branch is named after this run and starts from a commit on main.
        if (on_pr or match.group(2) != os.environ["GITHUB_RUN_ID"]
                or int(match.group(3)) > int(os.environ["GITHUB_RUN_ATTEMPT"])):
            raise SystemExit("Refusing to publish: the branch does not belong to this run.")
        git(*auth, "fetch", "origin", "refs/heads/main")
        git("merge-base", "--is-ancestor", base, "FETCH_HEAD")

verify_target()
env, summary, testing = apply(os.path.join(tmp, "claude-changes"), base)
changed = [path for path, _, _, _ in staged(base, env)]
scan(base, env, summary, testing)

run_url = f"{os.environ['GITHUB_SERVER_URL']}/{repo}/actions/runs/{os.environ['GITHUB_RUN_ID']}"

if not changed:
    comment(existing or issue, "Claude Code finished without changing any files." +
            (f"\n\n{summary}" if summary else "") + f"\n\n[Workflow run]({run_url})")
    raise SystemExit("No changes were produced.")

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

git(*auth, "push", "origin", f"{commit}:refs/heads/{branch}")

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
