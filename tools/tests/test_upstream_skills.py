"""The imported skills: `tools/upstream_skills.py` (decision 0001).

Each test makes a source repository in a temporary folder, with tags of known dates, and reads it
through a file path. No test uses the network.
"""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import upstream_skills as us

ROOT = Path(__file__).resolve().parents[2]
DAY = 86400
NOW = 1_800_000_000


def git(cwd, *args, date=None):
    environment = None
    if date is not None:
        environment = {**os.environ, "GIT_COMMITTER_DATE": f"{date} +0000", "GIT_AUTHOR_DATE": f"{date} +0000"}
    subprocess.run(
        ["git", "-c", "user.name=Tester", "-c", "user.email=tester@example.invalid", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
        env=environment,
    )


class UpstreamSkillsTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        tmp = Path(folder.name)
        environment = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
        environment.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_CEILING_DIRECTORIES=str(tmp))
        patcher = patch.dict(os.environ, environment, clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.source = tmp / "source"
        self.source.mkdir()
        git(self.source, "init", "-q", "-b", "main")
        self.write_source({"LICENSE": "MIT\n", "skills/s/SKILL.md": "one\n", "skills/s/MORE.md": "more\n", "other.md": "x\n"})
        self.release("v1.0.0", NOW - 60 * DAY)
        self.repo = tmp / "repo"
        self.skill = self.repo / us.SKILLS / "s"
        self.skill.mkdir(parents=True)
        (self.skill / us.CONFIG).write_text(
            f'[upstream]\nrepo = "{self.source.as_posix()}"\npath = "skills/s"\ntag = "v0.0.0"\n'
            'commit = "0"\nlicence = "LICENSE"\n\n[files]\n"SKILL.md" = "0"\n',
            encoding="utf-8",
        )
        self.assertEqual(self.update(), "changed v1.0.0")

    def write_source(self, files):
        for name, text in files.items():
            path = self.source / name
            if text is None:
                path.unlink()
                continue
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8", newline="\n")

    def release(self, tag, date):
        git(self.source, "add", "-A")
        git(self.source, "commit", "-q", "--allow-empty", "-m", tag, date=date)
        git(self.source, "tag", tag)

    def update(self, tag=None):
        return us.update(self.repo, "s", tag, 14, now=NOW)

    def test_update_writes_the_files_the_licence_and_the_hashes(self):
        self.assertEqual((self.skill / "SKILL.md").read_text(encoding="utf-8"), "one\n")
        self.assertEqual((self.skill / "LICENSE").read_text(encoding="utf-8"), "MIT\n")
        self.assertFalse((self.skill / "other.md").exists())
        config = us.read_config(self.skill)
        self.assertEqual(config["upstream"]["tag"], "v1.0.0")
        self.assertEqual(sorted(config["files"]), ["LICENSE", "MORE.md", "SKILL.md"])
        self.assertEqual(us.check(self.repo), [])

    def test_check_fails_on_a_hand_edit(self):
        (self.skill / "SKILL.md").write_text("one, edited\n", encoding="utf-8")
        errors = us.check(self.repo)
        self.assertEqual(len(errors), 1)
        self.assertIn("s/SKILL.md: not the upstream text", errors[0])

    def test_check_fails_on_a_missing_file_and_on_a_file_that_is_not_listed(self):
        (self.skill / "MORE.md").unlink()
        (self.skill / "NOTES.md").write_text("local\n", encoding="utf-8")
        errors = "\n".join(us.check(self.repo))
        self.assertIn("s/MORE.md: missing", errors)
        self.assertIn("s/NOTES.md: not in UPSTREAM.toml", errors)

    def test_check_ignores_a_skill_with_no_upstream_file(self):
        local = self.repo / us.SKILLS / "local"
        local.mkdir()
        (local / "SKILL.md").write_text("mine\n", encoding="utf-8")
        self.assertEqual(us.check(self.repo), [])

    def test_update_takes_the_newest_release_that_is_old_enough(self):
        self.write_source({"skills/s/SKILL.md": "two\n"})
        self.release("v1.1.0", NOW - 20 * DAY)
        self.write_source({"skills/s/SKILL.md": "three\n"})
        self.release("v1.2.0", NOW - 3 * DAY)
        self.release("v2.0.0-rc.1", NOW - 30 * DAY)
        self.assertEqual(self.update(), "changed v1.1.0")
        self.assertEqual((self.skill / "SKILL.md").read_text(encoding="utf-8"), "two\n")
        self.assertEqual(us.check(self.repo), [])

    def test_update_writes_nothing_when_the_folder_did_not_change(self):
        before = (self.skill / us.CONFIG).read_bytes()
        self.write_source({"other.md": "y\n"})
        self.release("v1.0.1", NOW - 20 * DAY)
        self.assertEqual(self.update(), "same v1.0.1")
        self.assertEqual((self.skill / us.CONFIG).read_bytes(), before)

    def test_update_deletes_a_file_that_the_source_deleted(self):
        self.write_source({"skills/s/MORE.md": None})
        self.release("v1.1.0", NOW - 20 * DAY)
        self.assertEqual(self.update(), "changed v1.1.0")
        self.assertFalse((self.skill / "MORE.md").exists())
        self.assertEqual(us.check(self.repo), [])

    def test_update_takes_a_given_tag_of_any_age(self):
        self.write_source({"skills/s/SKILL.md": "new\n"})
        self.release("v1.2.0", NOW - DAY)
        self.assertEqual(self.update("v1.2.0"), "changed v1.2.0")

    def test_update_refuses_when_no_release_is_old_enough(self):
        with self.assertRaisesRegex(us.UpstreamError, "14 days"):
            us.update(self.repo, "s", None, 14, now=NOW - 59 * DAY)

    def test_the_imported_skills_of_this_repository_are_the_upstream_text(self):
        self.assertEqual(us.check(ROOT), [])


if __name__ == "__main__":
    unittest.main()
