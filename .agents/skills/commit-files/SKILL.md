---
name: commit-files
description: Commit checks. Use it before each commit, and before you add a recording, a camera frame, an image or another large file to the repository.
---

# Commit files

## Camera recordings and camera frames

- Do not commit a camera recording (video or audio) or a camera frame (a still image or a raw frame
  from a camera). These files are large, and they can contain private information.
- The one exception is a golden reference file. Its path starts with an item of `golden_paths` in
  the table `[check_camera_media]` of `kit.toml`.
- A screenshot that shows a camera image is a camera frame. A chart, a diagram or a UI screenshot
  that shows no camera image is not a camera frame.
- A results folder can hold summaries, for example JSON, CSV and Markdown files. It must not hold
  the media.
- Keep large media outside the repository. To show a camera frame to the user, give its local path.

## Before the commit

1. Run `git diff --cached --name-only`. Examine each path.
2. When the commit adds or changes a skill, an `AGENTS.md` or a `CLAUDE.md`, load the skill
   [`writing-for-agents`](../writing-for-agents/SKILL.md). Review each changed text against it, and
   fix it before the commit. Keep each imported skill (a skill folder with an `UPSTREAM.toml`) as it
   is. Run `uv run python tools/upstream_skills.py check`. It must report no error.
3. Run `uv run python tools/check_camera_media.py`. It checks the files of the commit. It must print
   no refusal line. For each reminder line, open the image and make sure that it shows no camera
   image.
4. Commit only the files of your change: `git add <path>`, then `git commit -- <path>`.
5. Write the commit message as one plain English sentence. Do not use a type prefix, for example
   `feat:`. A change note in `changes/` gives the kind of a change, not the message. A commit that
   takes a kit version names that version.

## A recording or a frame is already committed

- Stop. Tell the user the path and the commit.
  `uv run python tools/check_camera_media.py --all` lists each tracked file that the rule refuses.
- Do not delete the file, rewrite the history or force-push without the approval of the user.
