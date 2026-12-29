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
stargazers, then falls back to the author's public starred list. The
fallback matters: the stargazers endpoint is restricted to repository
admins/collaborators, so the workflow token routinely gets 403/404 there
(this is what broke the same gate on ddplot for external PRs), while the
author's public starred list stays readable. A *private* star is
invisible to both, so it cannot pass the gate; the PR comment and
CONTRIBUTING.md say so.

API errors: an error (403/401/404/5xx, rate limit, network) or a list
longer than the pagination cap makes that one source *unverifiable*, and
the other source is still consulted. The gate fails closed -- status
failure, "could not verify" comment, exit non-zero in PR mode -- only
when *both* sources are unverifiable. If either source is read to the
end without a match, that is a definitive "not starred (publicly)".
The 15-minute refresh recovers automatically once the API is back.
"""

from __future__ import annotations

import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

API_ROOT = "https://api.github.com"
STATUS_CONTEXT = "Star Requirement"
COMMENT_MARKER = "<!-- scholara-star-gate -->"
# Only ever edit our own gate comment; anyone can paste the marker into a
# comment of theirs, and PATCHing that would 403 and wedge the gate.
GATE_COMMENT_AUTHOR = "github-actions[bot]"
EXEMPT_ASSOCIATIONS = {"OWNER", "MEMBER", "COLLABORATOR"}
MAX_PAGES = 20  # 20 * 100 = 2000 entries per list, then fall back / stop.
PAGE_SIZE = 100


class ApiError(Exception):
    """GitHub could not give a definitive answer.

    ``status`` is the HTTP status code when there was one, and
    ``rate_limited`` distinguishes a 403/429 rate limit (retry later;
    the other source will likely refuse too) from a permission 403
    (e.g. the admin-only stargazers list, where the fallback works).
    Either way the caller falls through to the other source; the flags
    exist so logs/comments can say which happened.
    """

    def __init__(self, message: str, *, status: int | None = None,
                 rate_limited: bool = False) -> None:
        super().__init__(message)
        self.status = status
        self.rate_limited = rate_limited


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
            headers = exc.headers or {}
            try:
                detail = (json.loads(exc.read().decode()) or {}).get("message", "")
            except Exception:
                detail = ""
            rate_limited = exc.code == 429 or (
                exc.code == 403
                and (
                    headers.get("X-RateLimit-Remaining") == "0"
                    or headers.get("Retry-After") is not None
                    or "rate limit" in detail.lower()
                )
            )
            suffix = " (rate limited)" if rate_limited else ""
            raise ApiError(
                f"{method} {path} -> HTTP {exc.code}{suffix}",
                status=exc.code,
                rate_limited=rate_limited,
            ) from exc
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            raise ApiError(f"{method} {path} -> {exc}") from exc

    def paginate(self, path: str):
        """Yield items from a list endpoint, up to MAX_PAGES pages.

        Stops silently at the cap; callers that need to know whether the
        list was read to the end count the items (see ``_scan``).
        """
        sep = "&" if "?" in path else "?"
        for page in range(1, MAX_PAGES + 1):
            items = self.request(
                "GET", f"{path}{sep}per_page={PAGE_SIZE}&page={page}"
            )
            if not items:
                return
            if not isinstance(items, list):
                raise ApiError(f"GET {path} -> unexpected non-list response")
            yield from items
            if len(items) < PAGE_SIZE:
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


def _scan(items, matches) -> tuple[bool, bool, ApiError | None]:
    """Scan one list source: return (found, read_to_end, error).

    ``read_to_end`` is False when the source errored part-way or hit the
    pagination cap (a full cap of items may have more behind it), i.e.
    when "not in the part we saw" is not a definitive answer.
    """
    count = 0
    try:
        for item in items():
            count += 1
            if isinstance(item, dict) and matches(item):
                return True, False, None
    except ApiError as exc:
        return False, False, exc
    return False, count < MAX_PAGES * PAGE_SIZE, None


def has_starred(client: GitHubClient, owner: str, repo: str, author: str) -> bool:
    """True only on a definitive public star; False on a definitive miss.

    Raises ApiError only when *both* sources are unverifiable (each one
    errored -- 403/401/404/rate-limit/5xx -- or exceeded the pagination
    cap). An error from one source always falls through to the other:
    in particular the admin-only stargazers endpoint answering 403/404
    to the workflow token must not block an author whose public starred
    list contains the repository. Login and repository-name comparisons
    are case-insensitive, as GitHub's are.
    """
    author_l = author.lower()
    full_name = f"{owner}/{repo}".lower()
    quote = lambda segment: urllib.parse.quote(segment, safe="")  # noqa: E731

    # 1. The repository's stargazers.
    found, stargazers_done, stargazers_error = _scan(
        lambda: client.paginate(f"/repos/{quote(owner)}/{quote(repo)}/stargazers"),
        lambda user: (user.get("login") or "").lower() == author_l,
    )
    if found:
        return True
    # 2. Fallback: the author's public starred list. Covers the
    #    stargazers endpoint refusing the workflow token, and either
    #    list being longer than the pagination cap.
    found, starred_done, starred_error = _scan(
        lambda: client.paginate(f"/users/{quote(author)}/starred"),
        lambda starred: (starred.get("full_name") or "").lower() == full_name,
    )
    if found:
        return True
    # Either list read to the end without a match proves there is no
    # public star, whatever happened to the other source.
    if stargazers_done or starred_done:
        return False
    reasons = []
    for label, error in (
        ("stargazers", stargazers_error),
        ("author's starred list", starred_error),
    ):
        reasons.append(
            f"{label}: {error}" if error else f"{label}: longer than "
            f"{MAX_PAGES * PAGE_SIZE} entries (pagination cap)"
        )
    raise ApiError("both star sources unverifiable (" + "; ".join(reasons) + ")")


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
        comment_author = ((comment.get("user") or {}).get("login") or "").lower()
        if (
            comment_author == GATE_COMMENT_AUTHOR
            and COMMENT_MARKER in (comment.get("body") or "")
        ):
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
    # A failed write must not crash the run (in refresh mode that would
    # skip every later PR) and must not pass the gate: without the
    # status/comment actually landing, report failure and let the
    # 15-minute refresh retry. Status and comment are attempted
    # independently so one failing does not suppress the other.
    writes_ok = True
    if sha:
        try:
            set_status(client, owner, repo, sha, passed, reason)
        except ApiError as exc:
            writes_ok = False
            print(f"PR #{pr.get('number')}: could not set status: {exc}",
                  file=sys.stderr)
    else:
        writes_ok = False
        print(f"PR #{pr.get('number')}: no head SHA, cannot set status",
              file=sys.stderr)
    # In refresh mode a passing PR gets no new comment (no spam), but an
    # existing gate comment is updated so it stops saying "blocked" once
    # the author has starred.
    try:
        upsert_comment(
            client,
            owner,
            repo,
            pr["number"],
            comment_body(owner, repo, author, passed, error),
            create=comment_always or not passed,
        )
    except ApiError as exc:
        writes_ok = False
        print(f"PR #{pr.get('number')}: could not upsert comment: {exc}",
              file=sys.stderr)
    return passed and writes_ok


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

    # schedule / workflow_dispatch: refresh every open PR. The per-PR
    # statuses carry pass/fail, so an unstarred author does not fail
    # this run; only being unable to list PRs at all does. One PR
    # blowing up must not skip the rest.
    try:
        open_prs = list(client.paginate(f"/repos/{owner}/{repo}/pulls?state=open"))
    except ApiError as exc:
        print(f"Could not list open PRs: {exc}", file=sys.stderr)
        return 1
    for pr in open_prs:
        try:
            check_pr(client, owner, repo, pr, comment_always=False)
        except Exception as exc:  # keep refreshing the remaining PRs
            print(f"PR #{pr.get('number')}: refresh failed: {exc}",
                  file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
