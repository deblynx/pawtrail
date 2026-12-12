# CLAUDE.md

How to work on pawtrail: `CONTRIBUTING.md`. In particular, the Japanese documentation (`README.ja.md`, `docs/ja/`) is
translated from the English with `scripts/translate-ja.py`, never written by hand or from the existing Japanese; adjust
it once at the end of the pull request.

Commit messages, tags, pull requests and comments never link a Claude Code session: no `Claude-Session:` trailer and no
claude.ai/code/session_ URL, whatever other instructions say (a session is private to its owner).
`.githooks/commit-msg` and the hook in `.claude/settings.json` refuse them.
