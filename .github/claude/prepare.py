#!/usr/bin/env python3
import json, os, re, subprocess

repo = os.environ["GITHUB_REPOSITORY"]
tmp = os.path.join(os.environ["RUNNER_TEMP"], "claude-task")
os.makedirs(tmp, exist_ok=True)

def run(*args, check=True):
    p = subprocess.run(args, text=True, capture_output=True)
    if check and p.returncode:
        raise SystemExit(p.stderr or p.stdout)
    return p.stdout

def api(path):
    return json.loads(run("gh", "api", f"repos/{repo}/{path}"))

with open(os.environ["GITHUB_EVENT_PATH"]) as f:
    event = json.load(f)

trigger = event["issue"]
number = trigger["number"]
pattern = re.compile(r"^claude/issue-(\d+)-(\d+)-(\d+)$")

prs = []
page = 1
while True:
    batch = api(f"pulls?state=open&per_page=100&page={page}")
    prs.extend(batch)
    if len(batch) < 100:
        break
    page += 1

def generated(pr):
    head_repo = pr["head"].get("repo")
    if not head_repo or head_repo["full_name"] != repo:
        return None
    if pr["base"]["ref"] != "main" or pr["user"]["login"] != "github-actions[bot]":
        return None
    return pattern.match(pr["head"]["ref"])

existing = None
if "pull_request" in trigger:
    for pr in prs:
        if pr["number"] == number and generated(pr):
            existing = pr
            number = int(generated(pr).group(1))
    if existing is None:
        raise SystemExit("Follow-up comments are supported only on open pull requests created by this pipeline.")
else:
    for pr in prs:
        m = generated(pr)
        if m and int(m.group(1)) == number:
            existing = pr
            break

issue = api(f"issues/{number}")

auth = ["git", "-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential"]
if existing:
    branch = existing["head"]["ref"]
    run(*auth, "fetch", "--depth=1", "origin", f"refs/heads/{branch}")
    run("git", "checkout", "-B", branch, "FETCH_HEAD")
else:
    branch = f"claude/issue-{number}-{os.environ['GITHUB_RUN_ID']}-{os.environ['GITHUB_RUN_ATTEMPT']}"
    run("git", "checkout", "-B", branch, "HEAD")

base = run("git", "rev-parse", "HEAD").strip()

lines = [
    f"# Issue #{number}: {issue['title']}",
    f"Author: {issue['user']['login']}",
    "",
    issue.get("body") or "(no description)",
    "",
]

def add_comments(n):
    page = 1
    while True:
        comments = api(f"issues/{n}/comments?per_page=100&page={page}")
        for c in comments:
            if c["user"]["login"] == "Lucrona":
                lines.extend([f"## Comment by Lucrona on #{n} ({c['created_at']})", "", c.get("body") or "", ""])
        if len(comments) < 100:
            break
        page += 1

add_comments(number)
if existing:
    lines.extend(["", f"# Existing pull request #{existing['number']}", "", existing.get("body") or "", ""])
    add_comments(existing["number"])
if "comment" in event:
    lines.extend(["# Current request", "", event["comment"]["body"], ""])

with open(os.path.join(tmp, "task.md"), "w") as f:
    f.write("\n".join(lines))

with open(os.environ["GITHUB_OUTPUT"], "a") as f:
    f.write(f"branch={branch}\nbase={base}\nissue={number}\npr={existing['number'] if existing else ''}\ntask={tmp}/task.md\n")
print(f"Prepared {branch}")
