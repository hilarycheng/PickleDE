"""GR and IF rules on a private seat with a fake greetd socket and synthetic accounts."""
from contextlib import ExitStack
import json
import os
from pathlib import Path
import runpy
import subprocess as sp
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
fixture = runpy.run_path(str(ROOT / "tests/greeter.py"))
Seat = fixture["Seat"]
receive, reply = fixture["receive"], fixture["reply"]


class Login(unittest.TestCase):
    def start(self, visible, accounts=("fixture", "second", "unlisted")):
        stack = self.enterContext(ExitStack())
        directory = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        Seat.__init__.__globals__.update(out=directory, BIN=self.bins)
        # Supply the account database before the compositor reads the public settings.
        changes = {} if visible is None else dict(visible_users=visible)
        seat = Seat(stack, self.driver, "1280x720", 100, radio=False, account="",
                    fixture_accounts=accounts, **changes)
        # Only focus the disposable outer host. Do not select an inner field.
        ctl = [self.bins / "picklede", "--ctl"]
        def host():
            windows = json.loads(sp.check_output([*ctl, "query"], env=seat.env, timeout=3))["windows"]
            return windows[0] if len(windows) == 1 and windows[0]["rect"] else None
        window = fixture["wait"](host)
        sp.run([*ctl, "focus", "window", str(window["id"])], env=seat.env,
               check=True, timeout=3, stdout=sp.DEVNULL)
        return seat

    def test_gr01_manual_when_empty_or_deleted(self):
        for users in ([], ["deleted"]):
            with self.subTest(users=users):
                seat = self.start(users)
                self.assertEqual(seat.state()["focus"], "User")
                seat.key(30, 48, 46, 28)
                seat.state(focus="Password")
                with fixture["begin"](seat, "abc") as conn:
                    reply(conn, "error", error_type="auth_error", description="rejected")
                    self.assertEqual(receive(conn)["type"], "cancel_session")
                seat.state(empty=True, focus="Password", busy=False)
                with fixture["begin"](seat, "abc"):
                    pass

    def test_gr02_single_valid_user_needs_only_password(self):
        for users in (["fixture"], ["deleted", "fixture"], ["fixture", "fixture"]):
            with self.subTest(users=users):
                seat = self.start(users)
                state = seat.state()
                self.assertEqual(state["focus"], "Password")
                self.assertFalse({"User", "Other", "Users"}.intersection(state["items"]))
                self.assertFalse(state["other"])
                with fixture["begin"](seat):
                    pass

    def test_gr03_gr04_dropdown_excludes_new_and_deleted_users(self):
        seat = self.start(["fixture", "deleted", "second"])
        state = seat.state()
        self.assertEqual(state["focus"], "Password")
        self.assertEqual(state.get("visible_users"), ["fixture", "second"])
        self.assertIn("Users", state["items"])
        seat.key(30)
        seat.state(empty=False)
        seat.click("Users")
        seat.key(108, 28)
        seat.state(empty=True, focus="Password")
        with fixture["begin"](seat, "second"):
            pass

    def test_if01_username_selection_and_clipboard(self):
        for copy, paste, cut in [(46, (29, 47), (29, 45)), (110, (42, 110), (42, 111))]:
            with self.subTest(copy=copy):
                seat = self.start(None)
                seat.key(30, 48)
                combo(seat, 29, 30)
                combo(seat, 29, copy)
                seat.key(14)
                combo(seat, *paste)
                combo(seat, 29, 30)
                combo(seat, *cut)
                combo(seat, *paste)
                seat.key(46, 28)
                seat.state(focus="Password")
                seat.key(30, 48, 46, 28)
                with seat.auth.accept()[0] as conn:
                    conn.settimeout(4)
                    self.assertEqual(receive(conn), dict(type="create_session", username="abc"))

    def test_if03_password_selection_replaces_secret_without_undo(self):
        seat = self.start(None)
        seat.key(45, 28)
        seat.state(focus="Password")
        seat.key(32, 18)
        combo(seat, 29, 30)
        seat.key(30, 48, 46)
        combo(seat, 29, 44)
        seat.key(28)
        with seat.auth.accept()[0] as conn:
            conn.settimeout(4)
            self.assertEqual(receive(conn), dict(type="create_session", username="x"))
            reply(conn, "auth_message", auth_message_type="secret", auth_message="Password")
            self.assertEqual(receive(conn), dict(type="post_auth_message_response", response="abc"))

    def test_if02_password_cannot_export_or_undo(self):
        for action in [(29, 46), (29, 110), (29, 45), (42, 111)]:
            with self.subTest(action=action):
                seat = self.start(None)
                seat.key(45)
                combo(seat, 29, 30)
                combo(seat, 29, 46)
                seat.key(28)
                seat.state(focus="Password")
                seat.key(30, 48)
                combo(seat, 29, 30)
                combo(seat, *action)
                seat.key(107)
                combo(seat, 42, 110)
                combo(seat, 29, 44)
                seat.key(28)
                with seat.auth.accept()[0] as conn:
                    conn.settimeout(4)
                    self.assertEqual(receive(conn), dict(type="create_session", username="x"))
                    reply(conn, "auth_message", auth_message_type="secret", auth_message="Password")
                    self.assertEqual(receive(conn), dict(type="post_auth_message_response", response="abx"))
                for path in (seat.log.name, seat.root / "login.json", seat.root / "state.json"):
                    self.assertNotIn(b"abx", Path(path).read_bytes())


def combo(seat, *keys):
    seat.send(*(f"key {k} 1" for k in keys), *(f"key {k} 0" for k in reversed(keys)))


if __name__ == "__main__":
    os.umask(0o077)
    Login.driver, Login.bins = map(lambda arg: Path(arg).resolve(strict=True), sys.argv[1:3])
    unittest.main(argv=sys.argv[:1])
