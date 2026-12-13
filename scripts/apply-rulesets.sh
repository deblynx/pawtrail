#!/usr/bin/env bash
# Applies the rulesets in .github/rulesets/*.json to a GitHub repository: a ruleset is created, or updated when one of
# the same name exists. Needs gh, logged in with admin rights on the repository.
#
#   scripts/apply-rulesets.sh [owner/repo]   (by default the repository of the current checkout)
set -euo pipefail
cd "$(dirname "$0")/.."
repo="${1:-$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null || git remote get-url origin | sed -E 's#.*github\.com[:/]##; s#\.git$##')}"
for file in .github/rulesets/*.json; do
  name="$(jq -r .name "$file")"
  id="$(gh api "repos/$repo/rulesets" --jq ".[] | select(.name == \"$name\") | .id")"
  if [ -z "$id" ]; then
    gh api -X POST "repos/$repo/rulesets" --input "$file" --jq '"created \(.name) (\(.id))"'
  else
    gh api -X PUT "repos/$repo/rulesets/$id" --input "$file" --jq '"updated \(.name) (\(.id))"'
  fi
done
