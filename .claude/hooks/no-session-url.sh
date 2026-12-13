#!/bin/sh
# Claude Code PreToolUse hook (Bash): refuses a git commit, tag or note, or a gh call (a pull request, an issue, a
# comment), whose text links a Claude Code session. Exit code 2 blocks the call and shows the message to Claude.
input="$(cat)"
printf '%s' "$input" | grep -Eiq 'Claude-Session:|claude\.ai/code/session_' || exit 0
printf '%s' "$input" | grep -Eq '(^|[^[:alnum:]_-])(git[^"]*[[:space:]](commit|tag|notes)|gh[[:space:]])' || exit 0
echo "This repository keeps Claude Code session links out of commits, tags, pull requests and comments: remove the Claude-Session line or the claude.ai/code/session_ URL." >&2
exit 2
