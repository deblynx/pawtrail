#!/usr/bin/env bash
# Mutation testing of the whole crate (or what the arguments select) on a machine of its own: checks what a run needs,
# picks the number of jobs from the cores and the memory, and keeps a record of the machine with the results.
# See docs/mutation-testing.md.
#
#   scripts/mutants.sh                        # the whole crate
#   scripts/mutants.sh --file src/verify.rs   # arguments go to cargo mutants
#   JOBS=16 scripts/mutants.sh                # another number of jobs
#   OUT_DIR=/data scripts/mutants.sh          # results in /data/mutants.out (default ./mutants.out)
#
# The mutants are pawtrail with its checks broken on purpose, and pawtrail removes directories (--out, the earlier
# run's temporary directory): run as a user of its own, not root, on a machine (or VM) without personal files.
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { echo "mutants.sh: $*" >&2; exit 1; }

# (MUTANTS_ALLOW_ROOT=1: in a throwaway container or VM, where root has nothing to lose)
[ "$(id -u)" -ne 0 ] || [ "${MUTANTS_ALLOW_ROOT:-}" = 1 ] ||
  fail "do not run as root: a mutant could write or remove anywhere (in a throwaway container or VM: MUTANTS_ALLOW_ROOT=1)"
command -v cargo-mutants >/dev/null || fail "cargo-mutants is not installed: cargo install cargo-mutants@27.1.0 --locked"
command -v strace >/dev/null || fail "strace is not installed"
command -v bwrap >/dev/null || fail "bubblewrap is not installed"
bwrap --ro-bind / / --dev /dev --proc /proc --unshare-net --unshare-pid -- true 2>/dev/null ||
  fail "bwrap cannot create a sandbox here (user namespaces off? on Ubuntu 24.04: kernel.apparmor_restrict_unprivileged_userns=0)"
node_major=$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)
[ "$node_major" -ge 22 ] || fail "Node 22 or later is needed"
[ -z "$(git status --porcelain -- src tests assets Cargo.toml Cargo.lock .cargo 2>/dev/null)" ] ||
  echo "mutants.sh: warning: uncommitted changes; the results will not match a commit" >&2

cores=$(nproc)
mem_gb=$(awk '/MemAvailable/ { print int($2 / 1048576) }' /proc/meminfo)
# Each job builds with several cores and needs a few GB (a build directory of ~1.1 GB on disk, too)
jobs=${JOBS:-$(( cores / 4 < mem_gb / 4 ? cores / 4 : mem_gb / 4 ))}
[ "$jobs" -ge 1 ] || jobs=1

export PAWTRAIL_REQUIRE_SANDBOX=1 PAWTRAIL_PROPTEST_CASES=${PAWTRAIL_PROPTEST_CASES:-200}
dir=${OUT_DIR:-.}
out=$dir/mutants.out
env_file=$(mktemp)
{
  echo "commit: $(git rev-parse HEAD 2>/dev/null || echo unknown)"
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "cores: $cores, memory available: ${mem_gb} GB, jobs: $jobs"
  echo "kernel: $(uname -r)"
  echo "$(cargo mutants --version), $(rustc --version), node $(node --version), $(strace -V | head -1), bwrap $(bwrap --version | cut -d' ' -f2)"
  echo "args: $*"
} > "$env_file"
echo "mutants.sh: $cores cores, ${mem_gb} GB available: $jobs jobs"

# Under load the tests take longer than the unmutated run alone: a higher floor for the timeout, so that a slow test is
# not counted as a timeout (counted as caught)
status=0
cargo mutants -j "$jobs" --minimum-test-timeout 120 --output "$dir" "$@" || status=$?
mv "$env_file" "$out/machine.txt"
n() { [ -f "$out/$1.txt" ] && wc -l < "$out/$1.txt" || echo 0; }
echo "mutants.sh: caught $(n caught), missed $(n missed), timeout $(n timeout), unviable $(n unviable); results in $out"
# cargo mutants exits 2 when mutants were missed, 3 on timeouts: results, not a failure of the run (4: the unmutated
# tests failed)
[ "$status" -le 3 ] || exit "$status"
