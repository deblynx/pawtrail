#!/usr/bin/env bash
# Mutation testing of the whole crate (or what the arguments select) on a machine of its own: checks what a run needs,
# looks at what the machine has free before it starts, limits the run's memory to that, picks the number of jobs from
# the free cores and that limit, and keeps a record of the machine with the results. See docs/mutation-testing.md.
#
#   scripts/mutants.sh --check                    # the checks and the plan only: what is free, the limit, the jobs
#   scripts/mutants.sh                            # the whole crate
#   scripts/mutants.sh --file src/verify.rs       # arguments go to cargo mutants
#   JOBS=16 scripts/mutants.sh                    # another number of jobs
#   MUTANTS_MEMORY_LIMIT=96G scripts/mutants.sh   # another limit for the whole run's memory
#   OUT_DIR=/data scripts/mutants.sh              # results in /data/mutants.out (default ./mutants.out)
#
# The mutants are pawtrail with its checks broken on purpose, and pawtrail removes directories (--out, the earlier
# run's temporary directory): run as a user of its own, not root, on a machine (or VM) without personal files.
#
# Memory: a mutant that stops a loop from advancing can take memory until its timeout. The whole run is limited to what
# the machine has free less a reserve for the system and its other users: with a cgroup (systemd-run --user) where it
# can make one, else by a watchdog that stops the largest process of the run when the run goes over the limit.
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { echo "mutants.sh: $*" >&2; exit 1; }
say() { echo "mutants.sh: $*" >&2; }

check_only=0
if [ "${1:-}" = --check ]; then
  check_only=1
  shift
fi

# (MUTANTS_ALLOW_ROOT=1: in a throwaway container or VM, where root has nothing to lose)
[ "$(id -u)" -ne 0 ] || [ "${MUTANTS_ALLOW_ROOT:-}" = 1 ] ||
  fail "do not run as root: a mutant could write or remove anywhere (in a throwaway container or VM: MUTANTS_ALLOW_ROOT=1)"
command -v cargo-mutants >/dev/null || fail "cargo-mutants is not installed: cargo install cargo-mutants@27.1.0 --locked"
command -v cargo-nextest >/dev/null || fail "cargo-nextest is not installed: cargo install cargo-nextest@0.9.151 --locked"
command -v strace >/dev/null || fail "strace is not installed"
command -v bwrap >/dev/null || fail "bubblewrap is not installed"
bwrap --ro-bind / / --dev /dev --proc /proc --unshare-net --unshare-pid -- true 2>/dev/null ||
  fail "bwrap cannot create a sandbox here (user namespaces off? on Ubuntu 24.04: kernel.apparmor_restrict_unprivileged_userns=0)"
node_major=$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)
[ "$node_major" -ge 22 ] || fail "Node 22 or later is needed"
[ -z "$(git status --porcelain -- src tests assets Cargo.toml Cargo.lock .cargo 2>/dev/null)" ] ||
  say "warning: uncommitted changes; the results will not match a commit"

# --- what the machine has, before the run ---
GIB=1048576 # KiB
kib() { awk -v k="$1:" '$1 == k { print $2 }' /proc/meminfo; }
total=$(kib MemTotal)
avail=$(kib MemAvailable)
swap_used=$(( $(kib SwapTotal) - $(kib SwapFree) ))
cores=$(nproc)
load=$(cut -d' ' -f1 /proc/loadavg)
busy=$(awk -v l="$load" 'BEGIN { printf "%d", l + 0.999 }')
idle=$(( cores - busy > 1 ? cores - busy : 1 ))
me=$(id -un)
# The machine's other users (login users, not system accounts) with what they use now, largest first
others=$(ps -eo uid=,user=,rss= | awk -v me="$me" '$1 >= 1000 && $2 != me && $2 != "nobody" { m[$2] += $3 }
  END { for (u in m) if (m[u] >= 102400) printf "%s %.1f GB\n", u, m[u] / 1048576 }' | sort -k2 -nr | paste -sd, - | sed 's/,/, /g')
sessions=$(who 2>/dev/null | awk -v me="$me" '$1 != me' | wc -l)

# The reserve left for the system and the other users: an eighth of the memory, at least 8 GB
reserve=$(( total / 8 > 8 * GIB ? total / 8 : 8 * GIB ))
if [ -n "${MUTANTS_MEMORY_LIMIT:-}" ]; then
  limit=$(awk -v v="$MUTANTS_MEMORY_LIMIT" 'BEGIN { n = v + 0; u = toupper(substr(v, length(v)));
    printf "%d", u == "T" ? n * 1073741824 : u == "G" ? n * 1048576 : u == "M" ? n * 1024 : n / 1024 }')
  [ "$limit" -le "$avail" ] || say "warning: MUTANTS_MEMORY_LIMIT is more than the machine has free ($(( avail / GIB )) GB)"
else
  limit=$(( avail - reserve ))
fi
# Each job builds with several cores and needs up to a few GB (and ~1.1 GB of disk for its copy and its build)
per_job=$(( 4 * GIB ))
if [ "$limit" -lt "$per_job" ]; then
  [ -z "${MUTANTS_MEMORY_LIMIT:-}" ] || fail "MUTANTS_MEMORY_LIMIT=$MUTANTS_MEMORY_LIMIT is less than one job needs (4 GB)"
  fail "only $(( avail / GIB )) GB free, $(( reserve / GIB )) GB of it kept for the system and other users: too little for one job (free memory, or set MUTANTS_MEMORY_LIMIT)"
fi
by_cores=$(( idle / 4 > 1 ? idle / 4 : 1 ))
by_memory=$(( limit / per_job ))
jobs=${JOBS:-$(( by_cores < by_memory ? by_cores : by_memory ))}
[ "$jobs" -ge 1 ] || jobs=1
[ $(( jobs * per_job )) -le "$limit" ] || say "warning: $jobs jobs may need more than the limit ($(( limit / GIB )) GB)"

# How the limit is kept: a cgroup if systemd can make one for this user and its memory limit holds (read back from inside
# a trial scope: without the memory controller delegated to the user, MemoryMax would be ignored), else the watchdog
cgroup_max=$(systemd-run --user --scope --quiet -p MemoryMax=1G -- \
  bash -c 'cat "/sys/fs/cgroup$(grep "^0::" /proc/self/cgroup | cut -d: -f3)/memory.max"' 2>/dev/null || true)
if [ -z "${MUTANTS_NO_CGROUP:-}" ] && [ "$cgroup_max" = 1073741824 ]; then
  method=cgroup
else
  method=watchdog
fi

plan=$(
  echo "machine: $cores cores, load $load ($idle idle); memory $(( total / GIB )) GB, $(( avail / GIB )) GB free, swap in use $(( swap_used / 1024 )) MB"
  echo "other users: ${others:-none using 100 MB or more}; $sessions other login sessions"
  echo "limit: $(( limit / GIB )) GB for the whole run ($(( reserve / GIB )) GB kept free), kept by the $method; jobs: $jobs"
)
echo "$plan" | sed 's/^/mutants.sh: /' >&2
[ "$swap_used" -lt $(( 4 * GIB )) ] || say "warning: the machine is swapping already; a run will be slow and press the others more"
[ "$idle" -ge 4 ] || say "warning: the cores are busy (load $load): the tests will be slow"
[ "$check_only" = 0 ] || exit 0

export PAWTRAIL_REQUIRE_SANDBOX=1 PAWTRAIL_PROPTEST_CASES=${PAWTRAIL_PROPTEST_CASES:-200}
dir=${OUT_DIR:-.}
out=$dir/mutants.out
env_file=$(mktemp)
kills=$(mktemp)
{
  echo "commit: $(git rev-parse HEAD 2>/dev/null || echo unknown)"
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "$plan"
  echo "kernel: $(uname -r)"
  echo "$(cargo mutants --version), $(rustc --version), node $(node --version), $(strace -V | head -1), bwrap $(bwrap --version | cut -d' ' -f2)"
  echo "args: $*"
} > "$env_file"

# Stops the largest process of the run (the tree under $1) while the run uses more than $2 KiB; writes what it stopped
watchdog() {
  set +e
  local root=$1 max=$2 log=$3
  while kill -0 "$root" 2>/dev/null; do
    ps -eo pid=,ppid=,rss= | awk -v root="$root" -v max="$max" '
      { parent[$1] = $2; rss[$1] = $3 }
      END {
        for (p in parent) {
          q = p; n = 0
          while (q != root && q + 0 > 1 && n < 100) { q = parent[q]; n++ }
          if (q == root) { sum += rss[p]; if (rss[p] > big) { big = rss[p]; top = p } }
        }
        if (sum > max && top != "") print top, big, sum
      }' | while read -r pid rss sum; do
      cmd=$(tr '\0\n' '  ' < "/proc/$pid/cmdline" 2>/dev/null | cut -c1-160)
      kill -KILL "$pid" 2>/dev/null &&
        echo "$(date -u +%H:%M:%SZ) stopped $pid at $(( rss / 1024 )) MB (the run: $(( sum / 1024 )) MB): $cmd" >> "$log"
    done
    sleep 1
  done
}

# Under load the tests take longer than the unmutated run alone: a higher floor for the timeout, so that a slow test is
# not counted as a timeout (counted as caught)
args=(-j "$jobs" --minimum-test-timeout 120 --output "$dir" "$@")
status=0
if [ "$method" = cgroup ]; then
  events=$(mktemp)
  # (inside the scope: its own memory.events say how many processes the kernel stopped at the limit)
  systemd-run --user --scope --quiet -p MemoryMax="${limit}K" -p MemorySwapMax=0 -- bash -c '
    cargo mutants "$@"; s=$?
    cat "/sys/fs/cgroup$(grep "^0::" /proc/self/cgroup | cut -d: -f3)/memory.events" > '"$events"' 2>/dev/null
    exit $s' _ "${args[@]}" || status=$?
  stopped=$(awk '$1 == "oom_kill" { print $2 }' "$events" 2>/dev/null)
  echo "memory: ${stopped:-?} processes stopped at the limit (cgroup oom_kill)" >> "$env_file"
  rm -f "$events"
else
  cargo mutants "${args[@]}" &
  run=$!
  watchdog "$run" "$limit" "$kills" &
  guard=$!
  wait "$run" || status=$?
  kill "$guard" 2>/dev/null || true
  wait "$guard" 2>/dev/null || true
  echo "memory: $(wc -l < "$kills") processes stopped at the limit (watchdog)" >> "$env_file"
  cat "$kills" >> "$env_file"
fi
rm -f "$kills"
if [ -d "$out" ]; then
  mv "$env_file" "$out/machine.txt"
else
  rm -f "$env_file"
fi
n() { [ -f "$out/$1.txt" ] && wc -l < "$out/$1.txt" || echo 0; }
say "caught $(n caught), missed $(n missed), timeout $(n timeout), unviable $(n unviable); results in $out"
[ ! -f "$out/machine.txt" ] || grep '^memory:' "$out/machine.txt" | sed 's/^/mutants.sh: /' >&2
# cargo mutants exits 2 when mutants were missed, 3 on timeouts: results, not a failure of the run (4: the unmutated
# tests failed)
[ "$status" -le 3 ] || exit "$status"
