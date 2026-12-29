#!/usr/bin/env python3
"""Star Requirement gate for Scholara pull requests.

A pull request may only merge once its author has starred
``Zul-Qarnain/scholara``. This script is run by
``.github/workflows/star-requirement.yml`` in two modes:

* ``pull_request_target`` (opened / reopened / synchronize): check that one
  PR, post or update the gate comment, set the ``Star Requirement`` commit
  status on the PR head, and exit non-zero when the author has not starred.
* ``schedule`` / ``workflow_dispatch``: re-check every open PR and refresh
  its head commit status. Starring a repository does not re-run PR checks,
  so this refresh (every 15 minutes) is how a newly starred author turns
  green without pushing again. The scheduled run itself always exits zero;
  the per-PR commit status carries the pass/fail.

Security: the workflow uses ``pull_request_target`` so it can comment and
set statuses on PRs from forks, but it only ever checks out and runs code
from the base repository. PR head code is never checked out or executed.

Exemptions: the repository owner, authors whose ``author_association`` is
OWNER / MEMBER / COLLABORATOR, and bots (``type == "Bot"`` or a login
ending in ``[bot]``, e.g. dependabot[bot]).

Star visibility: the check uses the workflow ``GITHUB_TOKEN`` only; no
personal token is stored. It looks for the author in the repository's
public stargazers, then falls back to the author's public starred list.
A *private* star is invisible to both, so it cannot pass the gate; the PR
comment and CONTRIBUTING.md say so.

API errors fail closed: if GitHub cannot be reached or answers with an
error, the PR is reported as not verified (status failure, exit non-zero
in PR mode) rather than silently passing. The 15-minute refresh recovers
automatically once the API is back, and a definitive "not starred" answer
never passes.
"""

from __future__ import annotations

import json
import os
import sys
import urllib.error
import urllib.request

API_ROOT = "https://api.github.com"
STATUS_CONTEXT = "Star Requirement"
COMMENT_MARKER = "<!-- scholara-star-gate -->"
EXEMPT_ASSOCIATIONS = {"OWNER", "MEMBER", "COLLABORATOR"}
MAX_PAGES = 20  # 20 * 100 = 2000 entries per list, then fall back / stop.


class ApiError(Exception):
    """GitHub could not give a definitive answer."""


class GitHubClient:
    """Minimal GitHub REST client over urllib (stdlib only)."""

    def __init__(self, token: str) -> None:
        self._token = token

    def request(self, method: str, path: str, payload: dict | None = None):
        url = path if path.startswith("http") else API_ROOT + path
        data = json.dumps(payload).encode() if payload is not None else None
        req = urllib.request.Request(url, data=data, method=method)
        req.add_header("Accept", "application/vnd.github+json")
        req.add_header("X-GitHub-Api-Version", "2022-11-28")
        if self._token:
            req.add_header("Authorization", f"Bearer {self._token}")
        if data is not None:
            req.add_header("Content-Type", "application/json")
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                body = resp.read().decode()
                return json.loads(body) if body else None
        except urllib.error.HTTPError as exc:
            raise ApiError(f"{method} {path} -> HTTP {exc.code}") from exc
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            raise ApiError(f"{method} {path} -> {exc}") from exc

    def paginate(self, path: str):
        """Yield items from a list endpoint, up to MAX_PAGES pages."""
        sep = "&" if "?" in path else "?"
        for page in range(1, MAX_PAGES + 1):
            items = self.request("GET", f"{path}{sep}per_page=100&page={page}")
            if not items:
                return
            yield from items
            if len(items) < 100:
                return


def is_exempt(pr: dict, repo_owner: str) -> bool:
    author = pr.get("user") or {}
    login = (author.get("login") or "").lower()
    if not login:
        return False
    if login == repo_owner.lower():
        return True
    if author.get("type") == "Bot" or login.endswith("[bot]"):
        return True
    return (pr.get("author_association") or "").upper() in EXEMPT_ASSOCIATIONS


def has_starred(client: GitHubClient, owner: str, repo: str, author: str) -> bool:
    """True only on a definitive public star. Raises ApiError otherwise."""
    author_l = author.lower()
    # 1. The repository's public stargazers.
    for user in client.paginate(f"/repos/{owner}/{repo}/stargazers"):
        if (user.get("login") or "").lower() == author_l:
            return True
    # 2. Fallback: the author's public starred list (covers the case where
    #    the stargazer list was longer than the pagination cap).
    full_name = f"{owner}/{repo}".lower()
    for starred in client.paginate(f"/users/{author}/starred"):
        if (starred.get("full_name") or "").lower() == full_name:
            return True
    return False


def evaluate_pr(client: GitHubClient, owner: str, repo: str, pr: dict) -> tuple[bool, str]:
    """Return (passed, reason). Raises ApiError if GitHub cannot answer."""
    author = (pr.get("user") or {}).get("login") or ""
    if is_exempt(pr, owner):
        return True, f"@{author} is exempt from the Star Requirement."
    if has_starred(client, owner, repo, author):
        return True, f"@{author} has starred {owner}/{repo}. Thank you!"
    return False, f"@{author} has not starred {owner}/{repo} yet."


def comment_body(owner: str, repo: str, author: str, passed: bool, error: bool = False) -> str:
    repo_url = f"https://github.com/{owner}/{repo}"
    if passed:
        return (
            f"{COMMENT_MARKER}\n"
            f"⭐ **Star Requirement satisfied.** Thanks for starring "
            f"[{owner}/{repo}]({repo_url}), @{author} — this PR can merge "
            f"once its other checks pass.\n"
        )
    if error:
        return (
            f"{COMMENT_MARKER}\n"
            f"⭐ **Star Requirement: could not verify yet.** GitHub's API did "
            f"not give a definitive answer for @{author}, so this PR stays "
            f"blocked for now (the gate fails closed). It re-checks "
            f"automatically every 15 minutes; no action is needed unless "
            f"you have not starred [{owner}/{repo}]({repo_url}) yet — in "
            f"that case, please star it (publicly: a private star is not "
            f"visible to the check).\n"
        )
    return (
        f"{COMMENT_MARKER}\n"
        f"⭐ **Star Requirement:** thanks for contributing, @{author}! "
        f"Before this PR can merge, please star "
        f"[{owner}/{repo}]({repo_url}) — one click, it really helps the "
        f"project.\n\n"
        f"After starring, the check turns green automatically within "
        f"15 minutes, or immediately if you push a new commit or reopen "
        f"the PR. Please star **publicly**: a private star is not visible "
        f"to the check and will keep this PR blocked.\n"
    )


def upsert_comment(
    client: GitHubClient,
    owner: str,
    repo: str,
    pr_number: int,
    body: str,
    *,
    create: bool = True,
) -> None:
    """Create the gate comment, or update the existing one in place.

    With ``create=False`` an existing gate comment is still updated (so a
    stale "blocked" comment turns into "satisfied" on refresh), but no
    new comment is posted.
    """
    for comment in client.paginate(f"/repos/{owner}/{repo}/issues/{pr_number}/comments"):
        if COMMENT_MARKER in (comment.get("body") or ""):
            if comment.get("body") != body:
                client.request(
                    "PATCH",
                    f"/repos/{owner}/{repo}/issues/comments/{comment['id']}",
                    {"body": body},
                )
            return
    if create:
        client.request(
            "POST", f"/repos/{owner}/{repo}/issues/{pr_number}/comments", {"body": body}
        )


def set_status(
    client: GitHubClient, owner: str, repo: str, sha: str, passed: bool, description: str
) -> None:
    client.request(
        "POST",
        f"/repos/{owner}/{repo}/statuses/{sha}",
        {
            "state": "success" if passed else "failure",
            "context": STATUS_CONTEXT,
            "description": description[:140],
            "target_url": f"https://github.com/{owner}/{repo}",
        },
    )


def check_pr(
    client: GitHubClient, owner: str, repo: str, pr: dict, *, comment_always: bool
) -> bool:
    """Check one PR, refresh its status/comment, return True if it passes."""
    author = (pr.get("user") or {}).get("login") or ""
    sha = (pr.get("head") or {}).get("sha") or ""
    try:
        passed, reason = evaluate_pr(client, owner, repo, pr)
        error = False
    except ApiError as exc:
        # Fail closed: an unverifiable author does not pass.
        passed, error = False, True
        reason = f"Could not verify star for @{author} ({exc}); will re-check."
    print(f"PR #{pr.get('number')} by @{author}: {'PASS' if passed else 'FAIL'} — {reason}")
    if sha:
        set_status(client, owner, repo, sha, passed, reason)
    # In refresh mode a passing PR gets no new comment (no spam), but an
    # existing gate comment is updated so it stops saying "blocked" once
    # the author has starred.
    upsert_comment(
        client,
        owner,
        repo,
        pr["number"],
        comment_body(owner, repo, author, passed, error),
        create=comment_always or not passed,
    )
    return passed


def main(env: dict | None = None) -> int:
    env = os.environ if env is None else env
    token = env.get("GITHUB_TOKEN", "")
    repository = env.get("GITHUB_REPOSITORY", "")
    if "/" not in repository:
        print("GITHUB_REPOSITORY (owner/repo) is required", file=sys.stderr)
        return 2
    owner, repo = repository.split("/", 1)
    event = env.get("EVENT_NAME", "")
    client = GitHubClient(token)

    if event == "pull_request_target":
        pr_number = env.get("PR_NUMBER", "")
        if not pr_number:
            print("PR_NUMBER is required for pull_request_target", file=sys.stderr)
            return 2
        try:
            pr = client.request("GET", f"/repos/{owner}/{repo}/pulls/{pr_number}")
        except ApiError as exc:
            print(f"Could not load PR #{pr_number}: {exc}", file=sys.stderr)
            return 1  # fail closed
        return 0 if check_pr(client, owner, repo, pr, comment_always=True) else 1

    # schedule / workflow_dispatch: refresh every open PR. The statuses
    # carry pass/fail, so this run itself succeeds.
    for pr in client.paginate(f"/repos/{owner}/{repo}/pulls?state=open"):
        check_pr(client, owner, repo, pr, comment_always=False)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
