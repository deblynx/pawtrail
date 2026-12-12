#!/bin/sh
# Runs every fuzz target for SECONDS seconds (default 60), JOBS at a time (default 1), from seeds/ into corpus/.
# Crashes are written to artifacts/<target>/; the log of each target to logs/<target>.log. The exit code is not 0 when a
# target failed (xargs gives 123 when one of its commands did).
set -u
cd "$(dirname "$0")"
SECONDS_EACH="${1:-60}"
JOBS="${2:-1}"
# The host's target, not cargo-fuzz's default (the target cargo-fuzz itself was built for: musl for a prebuilt binary,
# where the sanitizer does not build)
TARGET="$(rustc +nightly -vV | sed -n 's/^host: //p')"
mkdir -p logs
for t in $(cargo +nightly fuzz list); do
  mkdir -p "corpus/$t"
  cp -n seeds/"$t"/* "corpus/$t/" 2>/dev/null || true
  echo "$t"
done | xargs -P "$JOBS" -I{} sh -c "cargo +nightly fuzz run --target $TARGET {} corpus/{} -- -max_total_time=$SECONDS_EACH -rss_limit_mb=4096 -max_len=65536 > logs/{}.log 2>&1; s=\$?; echo \"{}: exit \$s\"; exit \$s"
