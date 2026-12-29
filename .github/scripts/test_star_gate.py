#!/usr/bin/env python3
"""Unit tests for star_gate.py (stdlib unittest, mocked GitHub API).

Run: python3 -m unittest discover -s .github/scripts -v
"""

import unittest

import star_gate
from star_gate import ApiError

OWNER, REPO = "Zul-Qarnain", "scholara"


class FakeClient:
    """Records calls and serves canned list/detail responses."""

    def __init__(self, stargazers=(), starred=(), comments=(), error_on=()):
        self.stargazers = list(stargazers)
        self.starred = list(starred)
        self.comments = list(comments)
        self.error_on = tuple(error_on)
        self.calls = []

    def request(self, method, path, payload=None):
        self.calls.append((method, path, payload))
        if any(fragment in path for fragment in self.error_on):
            raise ApiError(f"{method} {path} -> HTTP 503")
        if path.endswith("/comments") and method == "POST":
            self.comments.append({"id": 99, "body": payload["body"]})
            return {"id": 99}
        return {}

    def paginate(self, path):
        if any(fragment in path for fragment in self.error_on):
            raise ApiError(f"GET {path} -> HTTP 503")
        if "/stargazers" in path:
            yield from ({"login": name} for name in self.stargazers)
        elif "/starred" in path:
            yield from ({"full_name": name} for name in self.starred)
        elif "/comments" in path:
            yield from self.comments
        elif "/pulls" in path:
            yield from []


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

    def test_api_error_raises_not_passes(self):
        client = FakeClient(error_on=("/stargazers",))
        with self.assertRaises(ApiError):
            star_gate.evaluate_pr(client, OWNER, REPO, make_pr("newcomer"))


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
        client = FakeClient(stargazers=["newcomer"], comments=[{"id": 5, "body": old}])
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

    def test_refresh_pass_updates_stale_blocked_comment(self):
        old = star_gate.comment_body(OWNER, REPO, "newcomer", passed=False)
        client = FakeClient(stargazers=["newcomer"], comments=[{"id": 5, "body": old}])
        star_gate.check_pr(client, OWNER, REPO, make_pr("newcomer"), comment_always=False)
        patches = [c for c in client.calls if c[0] == "PATCH"]
        self.assertEqual(len(patches), 1)
        self.assertIn("satisfied", patches[0][2]["body"])


if __name__ == "__main__":
    unittest.main()
