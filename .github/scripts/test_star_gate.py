#!/usr/bin/env python3
"""Unit tests for star_gate.py (stdlib unittest, mocked GitHub API).

Run: python3 -m unittest discover -s .github/scripts -v
"""

import io
import unittest
import urllib.error
import urllib.parse
from unittest import mock

import star_gate
from star_gate import ApiError

OWNER, REPO = "Zul-Qarnain", "scholara"
BOT = {"login": "github-actions[bot]"}


class FakeClient:
    """Records calls and serves canned list/detail responses.

    ``errors`` maps a path fragment to an HTTP status (or a ready-made
    ApiError) raised for any request/pagination whose path contains it.
    ``error_on`` is the legacy shorthand for HTTP 503.
    """

    def __init__(self, stargazers=(), starred=(), comments=(), error_on=(),
                 errors=None, prs=()):
        self.stargazers = list(stargazers)
        self.starred = list(starred)
        self.comments = list(comments)
        self.prs = list(prs)
        self.errors = {fragment: 503 for fragment in error_on}
        self.errors.update(errors or {})
        self.calls = []

    def _maybe_raise(self, method, path):
        for fragment, error in self.errors.items():
            if fragment in path:
                if isinstance(error, ApiError):
                    raise error
                raise ApiError(f"{method} {path} -> HTTP {error}", status=error)

    def request(self, method, path, payload=None):
        self.calls.append((method, path, payload))
        self._maybe_raise(method, path)
        if path.endswith("/comments") and method == "POST":
            self.comments.append({"id": 99, "body": payload["body"], "user": BOT})
            return {"id": 99}
        return {}

    def paginate(self, path):
        self._maybe_raise("GET", path)
        if "/stargazers" in path:
            yield from ({"login": name} for name in self.stargazers)
        elif "/starred" in path:
            yield from ({"full_name": name} for name in self.starred)
        elif "/comments" in path:
            yield from self.comments
        elif "/pulls" in path:
            yield from self.prs


def make_pr(login, association="NONE", user_type="User", number=7, sha="abc123"):
    return {
        "number": number,
        "user": {"login": login, "type": user_type},
        "author_association": association,
        "head": {"sha": sha},
    }


class ExemptionTests(unittest.TestCase):
    def test_owner_exempt(self):
        self.assertTrue(star_gate.is_exempt(make_pr("Zul-Qarnain"), OWNER))

    def test_owner_case_insensitive(self):
        self.assertTrue(star_gate.is_exempt(make_pr("zul-qarnain"), OWNER))

    def test_bots_exempt(self):
        self.assertTrue(star_gate.is_exempt(make_pr("dependabot[bot]"), OWNER))
        self.assertTrue(star_gate.is_exempt(make_pr("github-actions[bot]"), OWNER))
        self.assertTrue(star_gate.is_exempt(make_pr("some-app", user_type="Bot"), OWNER))

    def test_associations_exempt(self):
        for association in ("OWNER", "MEMBER", "COLLABORATOR"):
            self.assertTrue(
                star_gate.is_exempt(make_pr("friend", association=association), OWNER)
            )

    def test_outsider_not_exempt(self):
        self.assertFalse(star_gate.is_exempt(make_pr("newcomer"), OWNER))
        self.assertFalse(
            star_gate.is_exempt(make_pr("newcomer", association="CONTRIBUTOR"), OWNER)
        )


class StarCheckTests(unittest.TestCase):
    def test_starred_author_passes_via_stargazers(self):
        client = FakeClient(stargazers=["alice", "NewComer"])
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertTrue(passed)

    def test_starred_author_passes_via_starred_fallback(self):
        client = FakeClient(stargazers=["alice"], starred=["Zul-Qarnain/scholara"])
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertTrue(passed)

    def test_unstarred_author_fails(self):
        client = FakeClient(stargazers=["alice"], starred=["someone/else"])
        passed, reason = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertFalse(passed)
        self.assertIn("has not starred", reason)

    def test_stargazers_error_falls_through_to_starred_list(self):
        # The ddplot failure: stargazers refuses the workflow token
        # (403/401/404) but the author's public starred list has the repo.
        for status in (403, 401, 404):
            with self.subTest(status=status):
                client = FakeClient(
                    starred=["Zul-Qarnain/scholara"],
                    errors={"/stargazers": status},
                )
                passed, _ = star_gate.evaluate_pr(
                    client, OWNER, REPO, make_pr("newcomer")
                )
                self.assertTrue(passed)

    def test_stargazers_403_and_not_starred_is_definitive_fail(self):
        client = FakeClient(
            starred=["someone/else"], errors={"/stargazers": 403}
        )
        passed, reason = star_gate.evaluate_pr(
            client, OWNER, REPO, make_pr("newcomer")
        )
        self.assertFalse(passed)
        self.assertIn("has not starred", reason)

    def test_rate_limited_stargazers_still_falls_through(self):
        client = FakeClient(
            starred=["Zul-Qarnain/scholara"],
            errors={"/stargazers": ApiError(
                "GET ... -> HTTP 403 (rate limited)",
                status=403, rate_limited=True)},
        )
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertTrue(passed)

    def test_both_sources_error_raises_not_passes(self):
        client = FakeClient(errors={"/stargazers": 403, "/starred": 503})
        with self.assertRaises(ApiError) as ctx:
            star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertIn("both star sources unverifiable", str(ctx.exception))

    def test_case_insensitive_login_and_repo_match(self):
        client = FakeClient(stargazers=["NEWCOMER"])
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("NewComer"))
        self.assertTrue(passed)
        client = FakeClient(
            starred=["zul-qarnain/SCHOLARA"], errors={"/stargazers": 404}
        )
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("NEWCOMER"))
        self.assertTrue(passed)

    def test_truncated_stargazers_plus_empty_starred_is_definitive_fail(self):
        cap = star_gate.MAX_PAGES * star_gate.PAGE_SIZE
        client = FakeClient(stargazers=[f"user{i}" for i in range(cap)])
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertFalse(passed)

    def test_both_lists_truncated_is_unverifiable(self):
        cap = star_gate.MAX_PAGES * star_gate.PAGE_SIZE
        client = FakeClient(
            stargazers=[f"user{i}" for i in range(cap)],
            starred=[f"owner/repo{i}" for i in range(cap)],
        )
        with self.assertRaises(ApiError):
            star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))


class PagingClient(star_gate.GitHubClient):
    """Real paginate() over canned pages, to prove page-2 handling."""

    def __init__(self, stargazer_pages=(), starred_pages=(), stargazers_status=None):
        super().__init__(token="")
        self.stargazer_pages = stargazer_pages
        self.starred_pages = starred_pages
        self.stargazers_status = stargazers_status
        self.requested = []

    def request(self, method, path, payload=None):
        self.requested.append(path)
        page = int(urllib.parse.parse_qs(
            urllib.parse.urlparse(path).query)["page"][0])
        if "/stargazers" in path:
            if self.stargazers_status:
                raise ApiError(f"GET {path} -> HTTP {self.stargazers_status}",
                               status=self.stargazers_status)
            pages = self.stargazer_pages
        else:
            pages = self.starred_pages
        return pages[page - 1] if page <= len(pages) else []


class PaginationTests(unittest.TestCase):
    def test_author_found_beyond_stargazers_page_1(self):
        page1 = [{"login": f"user{i}"} for i in range(100)]
        client = PagingClient(stargazer_pages=[page1, [{"login": "newcomer"}]])
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertTrue(passed)
        self.assertTrue(any("page=2" in p for p in client.requested))

    def test_repo_found_beyond_starred_page_1_after_stargazers_403(self):
        page1 = [{"full_name": f"owner/repo{i}"} for i in range(100)]
        client = PagingClient(
            starred_pages=[page1, [{"full_name": "Zul-Qarnain/scholara"}]],
            stargazers_status=403,
        )
        passed, _ = star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))
        self.assertTrue(passed)
        self.assertTrue(
            any("/starred" in p and "page=2" in p for p in client.requested)
        )


class ApiErrorTests(unittest.TestCase):
    def _http_error(self, code, headers, body=b'{"message": "API rate limit exceeded"}'):
        return urllib.error.HTTPError(
            "https://api.github.com/x", code, "err", headers, io.BytesIO(body)
        )

    def test_rate_limit_403_is_flagged(self):
        client = star_gate.GitHubClient(token="")
        error = self._http_error(403, {"X-RateLimit-Remaining": "0"})
        with mock.patch("urllib.request.urlopen", side_effect=error):
            with self.assertRaises(ApiError) as ctx:
                client.request("GET", "/repos/o/r/stargazers")
        self.assertEqual(ctx.exception.status, 403)
        self.assertTrue(ctx.exception.rate_limited)

    def test_permission_403_is_not_rate_limit(self):
        client = star_gate.GitHubClient(token="")
        error = self._http_error(
            403, {"X-RateLimit-Remaining": "4999"},
            b'{"message": "Resource not accessible by integration"}',
        )
        with mock.patch("urllib.request.urlopen", side_effect=error):
            with self.assertRaises(ApiError) as ctx:
                client.request("GET", "/repos/o/r/stargazers")
        self.assertEqual(ctx.exception.status, 403)
        self.assertFalse(ctx.exception.rate_limited)


class CheckPrTests(unittest.TestCase):
    def statuses(self, client):
        return [c for c in client.calls if "/statuses/" in c[1]]

    def test_unstarred_gets_failure_status_and_polite_comment(self):
        client = FakeClient()
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertFalse(passed)
        (method, path, payload), = self.statuses(client)
        self.assertEqual(payload["state"], "failure")
        self.assertEqual(payload["context"], "Star Requirement")
        self.assertEqual(len(client.comments), 1)
        body = client.comments[0]["body"]
        self.assertIn("https://github.com/Zul-Qarnain/scholara", body)
        self.assertIn("15 minutes", body)
        self.assertIn("private star", body)

    def test_starred_gets_success_status(self):
        client = FakeClient(stargazers=["newcomer"])
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertTrue(passed)
        self.assertEqual(self.statuses(client)[0][2]["state"], "success")

    def test_api_error_fails_closed(self):
        client = FakeClient(error_on=("/stargazers", "/starred"))
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertFalse(passed)
        self.assertEqual(self.statuses(client)[0][2]["state"], "failure")
        self.assertIn("could not verify", client.comments[0]["body"].lower())

    def test_comment_is_updated_not_duplicated(self):
        old = star_gate.comment_body(OWNER, REPO, "newcomer", passed=False)
        client = FakeClient(stargazers=["newcomer"], comments=[{"id": 5, "body": old, "user": BOT}])
        star_gate.check_pr(client, OWNER, REPO, make_pr("newcomer"), comment_always=True)
        patches = [c for c in client.calls if c[0] == "PATCH"]
        posts = [c for c in client.calls if c[0] == "POST" and c[1].endswith("/comments")]
        self.assertEqual(len(patches), 1)
        self.assertEqual(posts, [])
        self.assertIn("satisfied", patches[0][2]["body"])

    def test_refresh_pass_does_not_comment(self):
        client = FakeClient(stargazers=["newcomer"])
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=False
        )
        self.assertTrue(passed)
        self.assertEqual(client.comments, [])

    def test_stargazers_403_unstarred_gets_failure_status_and_comment(self):
        client = FakeClient(starred=["someone/else"],
                            errors={"/stargazers": 403})
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertFalse(passed)
        (method, path, payload), = self.statuses(client)
        self.assertEqual(payload["state"], "failure")
        self.assertEqual(payload["context"], "Star Requirement")
        self.assertEqual(len(client.comments), 1)
        # Definitive miss: polite ask, not "could not verify".
        self.assertIn("please star", client.comments[0]["body"])
        self.assertNotIn("could not verify", client.comments[0]["body"].lower())

    def test_stargazers_403_starred_gets_success_status(self):
        client = FakeClient(starred=["Zul-Qarnain/scholara"],
                            errors={"/stargazers": 403})
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertTrue(passed)
        self.assertEqual(self.statuses(client)[0][2]["state"], "success")

    def test_spoofed_marker_comment_is_not_edited(self):
        spoof = {"id": 5, "body": star_gate.COMMENT_MARKER + " fake",
                 "user": {"login": "mallory"}}
        client = FakeClient(stargazers=["newcomer"], comments=[spoof])
        star_gate.check_pr(client, OWNER, REPO, make_pr("newcomer"),
                           comment_always=True)
        self.assertEqual([c for c in client.calls if c[0] == "PATCH"], [])
        self.assertEqual(len(client.comments), 2)  # our own comment created

    def test_status_write_failure_fails_closed_but_still_comments(self):
        client = FakeClient(stargazers=["newcomer"],
                            errors={"/statuses/": 503})
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertFalse(passed)
        self.assertEqual(len(client.comments), 1)

    def test_comment_write_failure_fails_closed_but_status_lands(self):
        client = FakeClient(stargazers=["newcomer"],
                            errors={"/comments": 503})
        passed = star_gate.check_pr(
            client, OWNER, REPO, make_pr("newcomer"), comment_always=True
        )
        self.assertFalse(passed)
        self.assertEqual(self.statuses(client)[0][2]["state"], "success")

    def test_refresh_pass_updates_stale_blocked_comment(self):
        old = star_gate.comment_body(OWNER, REPO, "newcomer", passed=False)
        client = FakeClient(stargazers=["newcomer"], comments=[{"id": 5, "body": old, "user": BOT}])
        star_gate.check_pr(client, OWNER, REPO, make_pr("newcomer"), comment_always=False)
        patches = [c for c in client.calls if c[0] == "PATCH"]
        self.assertEqual(len(patches), 1)
        self.assertIn("satisfied", patches[0][2]["body"])


class MainRefreshTests(unittest.TestCase):
    def test_refresh_continues_past_a_failing_pr(self):
        bad = make_pr("newcomer", number=1, sha="badsha")
        good = make_pr("newcomer", number=2, sha="goodsha")
        client = FakeClient(stargazers=["newcomer"], prs=[bad, good],
                            errors={"/statuses/badsha": 503})
        env = {"GITHUB_TOKEN": "x", "GITHUB_REPOSITORY": f"{OWNER}/{REPO}",
               "EVENT_NAME": "schedule"}
        with mock.patch.object(star_gate, "GitHubClient",
                               lambda token: client):
            self.assertEqual(star_gate.main(env), 0)
        status_paths = [c[1] for c in client.calls if "/statuses/" in c[1]]
        self.assertTrue(any("goodsha" in p for p in status_paths))


if __name__ == "__main__":
    unittest.main()
