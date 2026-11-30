#!/bin/sh
# Coordination between several agents working one repository from separate git
# worktrees. Copy this next to index.py, inside the repo's roadmap/ directory.
#
# Two problems, one script:
#
#   WHO WORKS ON WHAT.  Each agent registers itself, claims a roadmap item, and
#   can see every other agent's claim plus the top-level paths its unmerged
#   commits already touch. That state lives in the *shared* git directory
#   (`git rev-parse --git-common-dir`), which every linked worktree resolves to
#   the same place, so it is visible from everywhere and committed nowhere. It
#   is deliberately ephemeral: the durable record of who did what stays the
#   roadmap item's status directory in git history.
#
#   WHO GETS TO BUILD.  Compiling, linking, testing and committing a large
#   workspace are memory-hungry enough that two at once can exhaust the machine.
#   `heavy` gates such a command behind a small semaphore, a free-memory floor,
#   and a transient systemd scope that confines an out-of-memory kill to the
#   command instead of the agent that started it.
#
# WHY THE SCOPE MATTERS. systemd-oomd kills whole cgroups, not single processes.
# A build started straight from an agent's terminal shares that terminal's
# scope, so killing the memory hog kills the agent and every one of its
# subprocesses with it. Running the build in its own transient scope makes the
# build the candidate and the only casualty.
#
# AND WHY IT HAS TO BE REAPED. That independence cuts both ways: a scope is
# owned by systemd, not by the shell that asked for it, so killing the wrapper
# leaves the compiler running with nobody watching it, while the slot -- an
# `flock` on that shell's file descriptor -- goes free the instant it dies. The
# pool then hands the slot straight back out with gigabytes of orphaned build
# still resident, and the next taker fails outright on the per-slot unit name.
# `acquire` therefore stops any scope still running on a slot it has just been
# granted, and `reap` sweeps the idle ones: holding a slot's lock *is* the proof
# that nobody is left watching what runs in its scope. See
# `reclaim_orphaned_scope`.
#
# Every command is safe to run from any worktree and any directory inside it.
# State mutations are serialised with flock(1).
set -eu

# --------------------------------------------------------------------------
# Locations
# --------------------------------------------------------------------------

# This script lives inside roadmap/, the same assumption index.py makes.
script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
roadmap_dir="${script_dir}"

if ! toplevel=$(git rev-parse --show-toplevel 2>/dev/null); then
  # As a PreToolUse hook this must never fail loudly: a hook exiting 2 *blocks*
  # the command it was asked about, so a shell command run outside any worktree
  # would become unrunnable. Exit 0 (allow) instead.
  if [ "${1:-}" = 'hook-pretooluse' ]; then
    exit 0
  fi
  echo "coord.sh: not inside a git worktree" >&2
  exit 2
fi

# --path-format=absolute keeps us from having to guess what the bare
# `--git-common-dir` output is relative to: in the primary worktree it is the
# literal string ".git", relative to the *current directory*, not the toplevel.
common_dir=$(git rev-parse --path-format=absolute --git-common-dir)

state_dir="${common_dir}/roadmap-coord"
agents_dir="${state_dir}/agents"
lock_file="${state_dir}/lock"

# --------------------------------------------------------------------------
# Configuration (defaults, then roadmap/coord.conf overrides them)
# --------------------------------------------------------------------------

# How many heavy operations may run at once.
SLOTS=2
# Seconds between polls while waiting for a slot or for memory.
POLL_INTERVAL=5
# The branch unmerged work is measured against. Empty = autodetect.
BASE_BRANCH=''
# Extended regex of commands considered "heavy" by the PreToolUse hook. Gate on
# what actually costs memory: `git commit` is here because a pre-commit hook
# typically runs the whole build and test suite, so committing *is* a build.
# `git push` is network-bound and deliberately absent -- making it wait for a
# build slot buys nothing and delays the one command that publishes work.
HEAVY_PATTERNS='(^|[;&|[:space:]])(cargo|git[[:space:]]+commit|make|ninja)([[:space:]]|$)'
# Command heads the hook will approve without a prompt once they are inside the
# coordinator, so that wrapping a build is cheaper for an agent than not
# wrapping it. An allow-list of *heads*, not a pattern over the whole string,
# so a new verb has to be added here on purpose. Keep it in step with
# HEAVY_PATTERNS: a build named there but missing here is one an agent must
# wrap *and* then sit at a prompt for, which is the worst of both. The tail of
# the list is the text filters a build line ends in. Anything unrecognised --
# including anything this cannot parse -- falls through to a normal prompt.
WRAPPED_ALLOW_HEADS='cargo make ninja rumdl typos mdbook shellcheck set cd pwd true echo printf cat tail head grep rg wc sort uniq cut date sleep'
# Outranks the allow-list, and applied twice: at command-head position, where
# it covers the wrappers stepped over below so `timeout 60 rm -rf x` cannot
# slip past as a `timeout`, and again against the payload as flat text, where
# it catches a word the operator-split failed to expose as a head at all.
# `git` is here whole: a commit is heavy, so it *is* wrapped, and committing is
# the one step in a build worth a human glance. The rest publish, delete or
# reach the network. Shell names are head-only -- see hook_wrapped_verdict.
WRAPPED_VETO='git rm mv cp ln install mkdir rmdir chmod chown dd curl wget ssh scp rsync sudo systemctl pkill kill xargs find sed awk tee python python3 sh bash zsh perl ruby node'
# Refuse to start a heavy command below this much available memory (MiB).
MIN_AVAIL_MB=0
MIN_AVAIL_EXCLUSIVE_MB=0
# A shell command; success means some other heavy build owns the machine.
EXTERNAL_LOAD_DETECT=''
# Run heavy commands inside a transient systemd scope.
USE_SCOPE=1
SCOPE_MEMORY_MAX='60%'
SCOPE_MEMORY_MAX_EXCLUSIVE='85%'
# Deliberately empty by default. A MemoryHigh far below the real working set
# does not throttle-then-succeed on a swapless machine, it thrashes reclaim
# forever -- which an agent cannot distinguish from a hang. An outright kill is
# more useful. Set this only just below SCOPE_MEMORY_MAX, if at all.
SCOPE_MEMORY_HIGH=''
# Scheduling share of a heavy command against everything else on the machine.
# systemd's default weight is 100; a lower weight lets an interactive desktop
# (or a game) take the CPU and disk first while a build still progresses at
# full speed on an otherwise idle machine. Empty leaves the property unset.
# Prefer a small weight to CPUWeight=idle: full starvation turns real-time
# test races into flakes. A scope cannot set Nice=, so SCOPE_NICE is applied
# with nice(1) inside it; empty or 0 skips that.
SCOPE_CPU_WEIGHT=''
SCOPE_IO_WEIGHT=''
SCOPE_NICE=''
# Where the slot files live. Override to a fixed path shared by several repos
# if agents work more than one workspace on the same machine -- memory is a
# property of the machine, not of the repository.
SLOT_DIR=''
# Admission through rationd, the machine-wide resource broker, instead of the
# slots above. rationd sees every repository, worktree, agent and portage at
# once, decides from live CPU/memory/IO pressure instead of a fixed count, and
# shows who waits for what and why in `ration status`. auto: use it when its
# socket answers and fall back to the slots when it does not (availability,
# not a bypass); 1: require it; 0: slots only. The transient scope below is
# kept either way: rationd decides *when* a command starts, the scope still
# confines an OOM kill to it.
USE_RATION=auto
RATION_BIN=ration
# What a heavy command costs, in ration's syntax (`cpu=8,mem=12G`). Empty lets
# rationd project it from the measured history of earlier runs of the same
# command family in this repository, which is usually what you want: set this
# only to override history for every command. The family is the first two
# words (`git commit`), but for cargo the subcommand plus what changes the cost:
# packages, --workspace, target selection, profile and features, e.g.
# `cargo build -p viewer --profile release` (see cargo_family).
RATION_COST=''
# The cost while rationd has no history yet for a command family -- the first
# runs, before which rationd would assume its small default cost and could
# admit several large commits side by side. For different values per family,
# redefine ration_default_cost below in coord.conf instead; match cargo
# families with a trailing * since they carry their options, e.g.
#   ration_default_cost() {
#     case "$1" in
#     'git commit') echo 'cpu=8,mem=16G' ;;
#     'cargo build'*' --workspace'*) echo 'cpu=16,mem=24G' ;;
#     'cargo build'*) echo 'cpu=8,mem=8G' ;;
#     *) echo 'cpu=4,mem=6G' ;;
#     esac
#   }
RATION_COST_DEFAULT=''
ration_default_cost() {
  printf '%s\n' "${RATION_COST_DEFAULT}"
}
# The cost of --exclusive, and of every heavy command while
# EXTERNAL_LOAD_DETECT reports an external build. Empty: all CPUs, plus
# MIN_AVAIL_EXCLUSIVE_MB of memory when that is set. A cost above the whole
# budget is admitted only once nothing but interactive work runs.
RATION_COST_EXCLUSIVE=''
# Named resources held while a `git commit` runs, space separated, e.g.
# 'checkout:puppet-saltation' for a checkout several tasks share. They must
# exist in rationd.toml. Empty: none (worktrees are separate checkouts).
RATION_COMMIT_LOCKS=''
# Give up waiting for admission after this long (e.g. '20m') and exit 75,
# "machine busy, retry later". Empty waits as long as it takes, like the slots.
RATION_MAX_WAIT=''
# Point cargo inside a heavy command at rationd's jobserver, so its rustc jobs
# draw tokens from the same budget -- counted against this command's grant
# first, since rationd attributes tokens by the scope's cgroup. Only when the
# device is writable and CARGO_MAKEFLAGS is not already set.
RATION_JOBSERVER=1
RATION_DEVICE=/dev/ration

if [ -f "${roadmap_dir}/coord.conf" ]; then
  # shellcheck source=/dev/null
  . "${roadmap_dir}/coord.conf"
fi

# Environment overrides, for one-off use.
SLOTS=${ROADMAP_COORD_SLOTS:-${SLOTS}}
USE_SCOPE=${ROADMAP_COORD_USE_SCOPE:-${USE_SCOPE}}
USE_RATION=${ROADMAP_COORD_USE_RATION:-${USE_RATION}}

if [ -z "${SLOT_DIR}" ]; then
  SLOT_DIR="${state_dir}/slots"
fi

# systemd unit names are global to the user, while the slot numbering is per
# pool, so mix the pool path into the name or two repositories would collide.
unit_prefix="roadmap-coord-$(printf '%s' "${SLOT_DIR}" | md5sum | cut -c1-8)"

# --------------------------------------------------------------------------
# Small helpers
# --------------------------------------------------------------------------

note() {
  echo "coord: $*" >&2
}

die() {
  echo "coord: $*" >&2
  exit 1
}

# The agent id is the systemd-escaped absolute worktree path. That is injective
# over the whole filesystem, so a worktree created under /tmp gets an id as
# distinct as one under ~/devel, and it decodes back to the path it came from.
agent_id() {
  if [ -n "${ROADMAP_COORD_AGENT:-}" ]; then
    printf '%s\n' "${ROADMAP_COORD_AGENT}"
  else
    systemd-escape --path "${toplevel}"
  fi
}

# Reverse of the above, for display.
agent_path() {
  systemd-escape --path --unescape "$1" 2>/dev/null || printf '%s\n' "$1"
}

# A short human label for messages. The full id encodes an absolute path and so
# can be very long; the worktree's own directory name is what a person actually
# recognises.
agent_label() {
  basename "$(agent_path "$1")"
}

# Read one KEY=VALUE line. The key is a literal we control, the value may
# contain spaces, so take everything after the first '='.
meta_get() {
  [ -f "$1" ] || return 0
  sed -n "s/^$2=//p" "$1" | head -n 1
}

mem_available_mb() {
  awk '/^MemAvailable:/ { printf "%d\n", $2 / 1024; exit }' /proc/meminfo
}

# Field 22 of /proc/<pid>/stat. The comm field can contain spaces and
# parentheses, so cut everything through the last ") " first; starttime is then
# the 20th remaining field.
proc_starttime() {
  [ -r "/proc/$1/stat" ] || return 1
  sed 's/.*) //' "/proc/$1/stat" | cut -d' ' -f20
}

# The cgroup of the *session* this script was invoked from -- in practice the
# terminal scope the agent runs in.
#
# This, not a pid, is what an agent's lifetime actually is. Every command an
# agent runs is a fresh short-lived shell, so recording $PPID would mark the
# agent dead the moment the command that registered it returned, and the next
# command would reap its own claim. The enclosing scope, by contrast, lives
# exactly as long as the agent session does.
agent_scope() {
  # Strip our own transient scope if we happen to be inside one, so a
  # registration from within `heavy` still names the session.
  sed -n 's|^0::||p' /proc/self/cgroup |
    sed 's|/roadmap-coord-[^/]*\.scope$||'
}

# An agent is alive when the session cgroup it registered from still exists.
# Falls back to pid liveness (with a start-time check, so a recycled pid cannot
# make a long-dead agent look busy) where no cgroup was recorded.
agent_alive() {
  _al_dir=$1
  _al_cg=$(meta_get "${_al_dir}/meta" cgroup)
  if [ -n "${_al_cg}" ]; then
    [ -d "/sys/fs/cgroup${_al_cg}" ]
    return $?
  fi
  _al_pid=$(meta_get "${_al_dir}/meta" pid)
  [ -n "${_al_pid}" ] || return 1
  kill -0 "${_al_pid}" 2>/dev/null || return 1
  _al_recorded=$(meta_get "${_al_dir}/meta" starttime)
  [ -n "${_al_recorded}" ] || return 0
  _al_now=$(proc_starttime "${_al_pid}" 2>/dev/null || echo '')
  [ "${_al_now}" = "${_al_recorded}" ]
}

# --------------------------------------------------------------------------
# State mutation, always under the mutex
# --------------------------------------------------------------------------

ensure_state() {
  mkdir -p "${agents_dir}" "${SLOT_DIR}"
  [ -f "${lock_file}" ] || : >"${lock_file}"
}

# with_lock <function> [args...]
with_lock() {
  ensure_state
  # A subshell so the lock is released by the shell exiting the block; the
  # called function only ever writes files, never variables we need back.
  (flock 9 && "$@") 9>"${lock_file}"
}

reap_dead() {
  [ -d "${agents_dir}" ] || return 0
  for _rd_dir in "${agents_dir}"/*; do
    [ -d "${_rd_dir}" ] || continue
    if ! agent_alive "${_rd_dir}"; then
      note "reaping dead agent $(agent_label "$(basename "${_rd_dir}")")"
      rm -rf "${_rd_dir}"
    fi
  done
}

do_register() {
  _dr_dir="${agents_dir}/$(agent_id)"
  mkdir -p "${_dr_dir}"
  {
    printf 'id=%s\n' "$(agent_id)"
    printf 'cgroup=%s\n' "${ROADMAP_COORD_CGROUP:-$(agent_scope)}"
    printf 'pid=%s\n' "${ROADMAP_COORD_PID:-${PPID}}"
    printf 'starttime=%s\n' "$(proc_starttime "${ROADMAP_COORD_PID:-${PPID}}" 2>/dev/null || echo '')"
    printf 'worktree=%s\n' "${toplevel}"
    printf 'branch=%s\n' "$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo '?')"
    printf 'host=%s\n' "$(hostname)"
    printf 'since=%s\n' "$(date -Is)"
  } >"${_dr_dir}/meta"
}

# --------------------------------------------------------------------------
# Unmerged-work awareness
# --------------------------------------------------------------------------

resolve_base() {
  if [ -n "${BASE_BRANCH}" ]; then
    printf '%s\n' "${BASE_BRANCH}"
    return 0
  fi
  if _rb=$(git symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null); then
    printf '%s\n' "${_rb}"
    return 0
  fi
  for _rb in master main; do
    if git rev-parse --verify --quiet "${_rb}" >/dev/null 2>&1; then
      printf '%s\n' "${_rb}"
      return 0
    fi
  done
  printf '%s\n' 'HEAD'
}

do_unmerged() {
  _du_dir="${agents_dir}/$(agent_id)"
  mkdir -p "${_du_dir}"
  _du_base=$(resolve_base)
  _du_branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo '?')

  if [ "${_du_base}" = 'HEAD' ] || ! git rev-parse --verify --quiet "${_du_base}" >/dev/null 2>&1; then
    {
      printf 'branch=%s\n' "${_du_branch}"
      printf 'base=\n'
      printf 'commits=0\n'
      printf 'paths=\n'
    } >"${_du_dir}/unmerged"
    return 0
  fi

  _du_commits=$(git rev-list --count "${_du_base}..HEAD" 2>/dev/null || echo 0)
  # Top-level path components only: in a cargo workspace that is the crate, and
  # crate-level overlap is what "two agents rewriting the same code" looks like.
  _du_paths=$(git diff --name-only "${_du_base}...HEAD" 2>/dev/null |
    cut -d/ -f1 | sort -u | tr '\n' ' ' | sed 's/ *$//')
  {
    printf 'branch=%s\n' "${_du_branch}"
    printf 'base=%s\n' "${_du_base}"
    printf 'commits=%s\n' "${_du_commits}"
    printf 'paths=%s\n' "${_du_paths}"
  } >"${_du_dir}/unmerged"
}

# --------------------------------------------------------------------------
# Claims
# --------------------------------------------------------------------------

# Ask index.py where an item lives. Absent or unknown id is not fatal here --
# a repo may adopt coord.sh before teaching index.py --locate.
locate_item() {
  [ -x "${roadmap_dir}/index.py" ] || return 1
  python3 "${roadmap_dir}/index.py" --locate "$1" 2>/dev/null
}

claim_holder() {
  [ -d "${agents_dir}" ] || return 0
  for _ch_dir in "${agents_dir}"/*; do
    [ -f "${_ch_dir}/claim" ] || continue
    [ "$(basename "${_ch_dir}")" != "$(agent_id)" ] || continue
    if [ "$(meta_get "${_ch_dir}/claim" task)" = "$1" ]; then
      basename "${_ch_dir}"
      return 0
    fi
  done
}

do_claim() {
  _dc_task=$1
  _dc_subsystem=$2
  _dc_note=$3

  _dc_holder=$(claim_holder "${_dc_task}")
  if [ -n "${_dc_holder}" ]; then
    die "'${_dc_task}' is already claimed by $(agent_label "${_dc_holder}") ($(agent_path "${_dc_holder}"))"
  fi

  # Warn -- never refuse -- when someone else is in the same area. An import
  # conflict is cheap; two rewrites of one subsystem are not.
  if [ -n "${_dc_subsystem}" ]; then
    for _dc_dir in "${agents_dir}"/*; do
      [ -f "${_dc_dir}/claim" ] || continue
      [ "$(basename "${_dc_dir}")" != "$(agent_id)" ] || continue
      if [ "$(meta_get "${_dc_dir}/claim" subsystem)" = "${_dc_subsystem}" ]; then
        note "WARNING: $(agent_label "$(basename "${_dc_dir}")") is also working on '${_dc_subsystem}'"
      fi
    done
  fi

  _dc_dir="${agents_dir}/$(agent_id)"
  mkdir -p "${_dc_dir}"
  {
    printf 'task=%s\n' "${_dc_task}"
    printf 'subsystem=%s\n' "${_dc_subsystem}"
    printf 'note=%s\n' "${_dc_note}"
    printf 'since=%s\n' "$(date -Is)"
  } >"${_dc_dir}/claim"
}

do_release() {
  rm -f "${agents_dir}/$(agent_id)/claim"
}

# --------------------------------------------------------------------------
# The heavy-operation semaphore
# --------------------------------------------------------------------------

held_slot=''
exclusive=0
# 1 while this heavy command is admitted by rationd rather than by a slot.
use_ration=0
# The rationd history key's command family: the first two words of the
# command, after any leading VAR=value assignments.
ration_family=''

# Whether rationd decides admission for this command. Asking costs one socket
# round trip; an unreachable rationd under `auto` falls back to the slots.
ration_available() {
  case "${USE_RATION}" in
  0) return 1 ;;
  1 | auto) ;;
  *) die "USE_RATION must be auto, 1 or 0, not '${USE_RATION}'" ;;
  esac
  if command -v "${RATION_BIN}" >/dev/null 2>&1 &&
    "${RATION_BIN}" status --json >/dev/null 2>&1; then
    return 0
  fi
  if [ "${USE_RATION}" = '1' ]; then
    die "rationd is required (USE_RATION=1) but '${RATION_BIN} status' failed"
  fi
  return 1
}

# Sets ration_family, the history key's command family, from the command's
# argv: the first two words, except for cargo (cargo_family). Looks inside
# `sh -c '<cmd> > "$LOG" 2>&1'`, the shape recommended for keeping a build log,
# by splitting the string on whitespace up to its first redirection or
# operator -- crude, but only a key, never something that runs.
set_ration_family() {
  while [ $# -gt 0 ]; do
    case "$1" in
    *=*) shift ;;
    *) break ;;
    esac
  done
  case "${1:-}" in
  sh | bash | dash | zsh)
    if [ "${2:-}" = '-c' ] && [ -n "${3:-}" ]; then
      _rf_script=$3
      set -f
      # shellcheck disable=SC2086 # the word splitting is the point
      set -- ${_rf_script}
      set +f
      # Rotate through the words: each original is shifted off the front and,
      # if kept, appended. The first segment that is not `set ...` or `cd ...`
      # is the command; its first operator or redirection ends it.
      _rf_n=$#
      _rf_kept=0
      _rf_skip=0
      _rf_target=0
      while [ "${_rf_n}" -gt 0 ]; do
        _rf_word=$1
        shift
        _rf_n=$((_rf_n - 1))
        # `word;` is a word followed by an operator
        _rf_ends=0
        case "${_rf_word}" in
        ?*';')
          _rf_word=${_rf_word%;}
          _rf_ends=1
          ;;
        esac
        case "${_rf_word}" in
        '>' | '>>' | '<' | [0-9]'>' | [0-9]'>>' | '&>')
          # a redirection whose target is the next word
          _rf_ends=1
          _rf_target=1
          ;;
        ';' | '&&' | '||' | '|' | '&' | *'>'* | *'<'*) _rf_ends=1 ;;
        set | cd | export)
          if [ "${_rf_kept}" -gt 0 ]; then
            set -- "$@" "${_rf_word}"
          else
            _rf_skip=1
          fi
          ;;
        *)
          if [ "${_rf_target}" -eq 1 ]; then
            _rf_target=0
          elif [ "${_rf_skip}" -eq 0 ]; then
            set -- "$@" "${_rf_word}"
            _rf_kept=$((_rf_kept + 1))
          fi
          ;;
        esac
        if [ "${_rf_ends}" -eq 1 ]; then
          if [ "${_rf_kept}" -gt 0 ]; then
            while [ "${_rf_n}" -gt 0 ]; do
              shift
              _rf_n=$((_rf_n - 1))
            done
            break
          fi
          _rf_skip=0
        fi
      done
      if [ $# -gt 0 ]; then
        set_ration_family "$@"
        return 0
      fi
      set -- sh -c
    fi
    ;;
  esac
  if [ "${1:-}" = 'cargo' ]; then
    shift
    cargo_family "$@"
    return 0
  fi
  ration_family=$(printf '%s %s' "${1:-}" "${2:-}" | sed 's/ *$//')
}

# The family of a cargo command: the subcommand (two words for cargo's
# subcommands with subcommands, e.g. `nextest run`), the packages sorted, and
# the options that change what is built and so what it costs. Everything else
# -- paths, test name filters, arguments after `--`, output options -- is
# dropped, so `cargo build -p a --release` gets one stable history whatever
# else varies, and is not mixed with a full `cargo build --workspace`.
cargo_family() {
  _cf_sub=''
  _cf_packages=''
  _cf_flags=''
  _cf_profile=''
  _cf_features=''
  while [ $# -gt 0 ]; do
    case "$1" in
    --) break ;;
    +*) ;;
    -p | --package)
      [ $# -ge 2 ] || break
      _cf_packages="${_cf_packages}
$2"
      shift
      ;;
    -p?*) _cf_packages="${_cf_packages}
${1#-p}" ;;
    --package=*) _cf_packages="${_cf_packages}
${1#--package=}" ;;
    --profile)
      [ $# -ge 2 ] || break
      _cf_profile=$2
      shift
      ;;
    --profile=*) _cf_profile=${1#--profile=} ;;
    --release | -r) _cf_profile='release' ;;
    -F | --features)
      [ $# -ge 2 ] || break
      _cf_features="${_cf_features},$2"
      shift
      ;;
    --features=*) _cf_features="${_cf_features},${1#--features=}" ;;
    --workspace | --all) _cf_flags="${_cf_flags} --workspace" ;;
    --all-targets | --lib | --bins | --tests | --benches | --examples | --doc | \
      --all-features | --no-default-features | --feature-powerset | --each-feature)
      _cf_flags="${_cf_flags} $1"
      ;;
    # options of cargo itself or of the subcommand that take a value
    --manifest-path | --target-dir | --config | -Z | --color | -C | --target | \
      -j | --jobs | --message-format | --bin | --test | --bench | --example | \
      --exclude | --cargo-profile | --partition | -E | --filterset | --depth)
      shift
      ;;
    -*) ;;
    *)
      if [ -z "${_cf_sub}" ]; then
        _cf_sub=$1
      elif [ "${_cf_sub}" = 'nextest' ] || [ "${_cf_sub}" = 'llvm-cov' ]; then
        case "${_cf_sub}" in
        *' '*) ;;
        *) _cf_sub="${_cf_sub} $1" ;;
        esac
      fi
      ;;
    esac
    shift
  done
  ration_family="cargo ${_cf_sub}"
  if [ -n "${_cf_packages}" ]; then
    for _cf_package in $(printf '%s\n' "${_cf_packages}" | sed '/^$/d' | sort -u); do
      ration_family="${ration_family} -p ${_cf_package}"
    done
  fi
  # a fixed order, whatever order the options came in
  for _cf_flag in --workspace --all-targets --lib --bins --tests --benches \
    --examples --doc --all-features --no-default-features --feature-powerset \
    --each-feature; do
    case "${_cf_flags} " in
    *" ${_cf_flag} "*) ration_family="${ration_family} ${_cf_flag}" ;;
    esac
  done
  if [ -n "${_cf_profile}" ] && [ "${_cf_profile}" != 'dev' ]; then
    ration_family="${ration_family} --profile ${_cf_profile}"
  fi
  if [ -n "${_cf_features}" ]; then
    _cf_features=$(printf '%s\n' "${_cf_features}" | tr ', ' '\n' |
      sed '/^$/d' | sort -u | paste -sd, -)
    ration_family="${ration_family} --features ${_cf_features}"
  fi
}

# The cost to request, empty for rationd's projection.
ration_cost() {
  if [ "${exclusive}" -eq 1 ]; then
    if [ -n "${RATION_COST_EXCLUSIVE}" ]; then
      printf '%s\n' "${RATION_COST_EXCLUSIVE}"
    elif [ "${MIN_AVAIL_EXCLUSIVE_MB}" -gt 0 ]; then
      printf 'cpu=%s,mem=%sM\n' "$(nproc)" "${MIN_AVAIL_EXCLUSIVE_MB}"
    else
      printf 'cpu=%s\n' "$(nproc)"
    fi
  elif [ -n "${RATION_COST}" ]; then
    printf '%s\n' "${RATION_COST}"
  else
    _rco_default=$(ration_default_cost "${ration_family}")
    [ -n "${_rco_default}" ] || return 0
    # One more round trip, only when a fallback is configured: the history
    # wins as soon as there is any.
    _rco_runs=$("${RATION_BIN}" plan --repo "${common_dir}" \
      --binary "$(ration_binary)" 2>/dev/null |
      sed -n 's/.*"runs": *\([0-9][0-9]*\).*/\1/p' | head -n 1)
    if [ "${_rco_runs:-0}" -eq 0 ]; then
      printf '%s\n' "${_rco_default}"
    fi
  fi
}

# The history key's binary. One per command family, not one `coord` binary
# with the family as the test: rationd projects an unknown test from the
# median of its binary, which suits the tests of one test binary but would
# give a first `git commit` the cost of the cheap commands seen so far.
ration_binary() {
  printf 'coord %s\n' "${ration_family}"
}

external_load() {
  [ -n "${EXTERNAL_LOAD_DETECT}" ] || return 1
  sh -c "${EXTERNAL_LOAD_DETECT}" >/dev/null 2>&1
}

slot_is_held() {
  # Probe by trying to take it. Succeeding means it was free, so invert.
  if (flock -n -x 8) 8>"${SLOT_DIR}/slot.$1" 2>/dev/null; then
    return 1
  fi
  return 0
}

# True while an --exclusive operation holds the gate. Needed because such an
# operation deliberately takes no numbered slot, so without this it would be
# invisible in `status` -- every slot would read "free" while the machine was in
# fact reserved, which is exactly backwards from what the reader needs to know.
# A normal holder takes the gate *shared*, so the shared probe still succeeds
# and is correctly not reported here.
exclusive_is_held() {
  [ -e "${SLOT_DIR}/gate" ] || return 1
  if (flock -n -s 7) 7>"${SLOT_DIR}/gate" 2>/dev/null; then
    return 1
  fi
  return 0
}

# Take back the RAM of a build whose launcher is gone, and the unit name with it.
#
# THE LEAK. A slot is an `flock` held by the wrapper shell, and the kernel drops
# it the instant that process dies. The scope, by contrast, is owned by systemd,
# so the compiler inside it runs on. SIGKILL the wrapper -- which is what killing
# an agent's background task does when SIGTERM is not enough, and SIGTERM alone
# never reaches the trap here anyway, because a POSIX shell defers a handler
# while it waits on a foreground child -- and the pool is left believing the slot
# is free while several gigabytes of unwatched build are still resident. The next
# taker of that slot then fails outright, because the per-slot unit name is still
# in use:
#
#   Failed to start transient scope unit: Unit roadmap-coord-<pool>-1.scope
#   was already loaded or has a fragment file.
#
# THE PROOF THAT IT IS AN ORPHAN. Called with slot `$1`'s lock **held**. That
# lock is the one thing a live wrapper keeps for exactly as long as its build
# runs, so a scope still active on a slot we have just been granted has nobody
# left watching it. No cgroup-emptiness test is involved -- an orphan is usually
# very much non-empty, which is the whole problem -- and no race is possible,
# because the lock in hand is the mutex.
#
# WHY NOT JUST COUNT IT. Treating the orphan as occupancy and waiting is
# strictly worse: the memory is gone either way, and the slot would then be
# blocked on work nobody is ever going to look at.
reclaim_orphaned_scope() {
  [ "${USE_SCOPE}" = "1" ] || return 0
  command -v systemctl >/dev/null 2>&1 || return 0
  systemctl --user is-active --quiet "${unit_prefix}-$1.scope" 2>/dev/null || return 0
  note "reclaiming slot $1: a build whose launcher is gone still holds its scope"
  systemctl --user stop "${unit_prefix}-$1.scope" >/dev/null 2>&1 || true
}

# Stop every orphaned build the pool is still paying for -- `reap`'s half of the
# job above, for the slots nobody is about to take.
#
# An orphan is only noticed at the moment its slot is next acquired, which can be
# a long time on an idle pool. This is the sweep that does not wait for that: for
# each slot, take the lock; succeeding *is* the proof that no wrapper holds it,
# so any scope still active on it is orphaned. The lock is dropped again
# immediately -- this reserves nothing, it only asks a question.
sweep_orphaned_scopes() {
  [ "${USE_SCOPE}" = "1" ] || return 0
  command -v systemctl >/dev/null 2>&1 || return 0
  ensure_state
  _so_n=1
  while [ "${_so_n}" -le "${SLOTS}" ]; do
    if ! slot_is_held "${_so_n}"; then
      reclaim_orphaned_scope "${_so_n}"
    fi
    _so_n=$((_so_n + 1))
  done
  # Commands admitted by rationd hold no slot lock, so the proof differs: the
  # wrapper's pid (with its start time, against pid reuse) is gone while its
  # scope is still active. Such an orphan keeps its rationd grant -- `ration
  # run` lives inside the scope -- so the budget stays honest meanwhile, but
  # nobody is waiting for the result.
  for _so_owner in "${SLOT_DIR}"/slot.r*.owner; do
    [ -f "${_so_owner}" ] || continue
    if ration_owner_alive "${_so_owner}"; then
      continue
    fi
    _so_slot=$(basename "${_so_owner}" .owner)
    _so_slot=${_so_slot#slot.}
    if systemctl --user is-active --quiet "${unit_prefix}-${_so_slot}.scope" 2>/dev/null; then
      note "stopping ${unit_prefix}-${_so_slot}.scope: its launcher is gone"
      systemctl --user stop "${unit_prefix}-${_so_slot}.scope" >/dev/null 2>&1 || true
    fi
    rm -f "${_so_owner}"
  done
}

# Whether the wrapper that wrote a rationd-mode owner file still runs.
ration_owner_alive() {
  _roa_pid=$(meta_get "$1" pid)
  [ -n "${_roa_pid}" ] || return 1
  kill -0 "${_roa_pid}" 2>/dev/null || return 1
  _roa_recorded=$(meta_get "$1" starttime)
  [ -n "${_roa_recorded}" ] || return 0
  [ "$(proc_starttime "${_roa_pid}" 2>/dev/null || echo '')" = "${_roa_recorded}" ]
}

release_slot() {
  if [ -n "${held_slot}" ]; then
    rm -f "${SLOT_DIR}/slot.${held_slot}.owner"
  fi
}

wait_for_memory() {
  if [ "${ROADMAP_COORD_NO_MEM_GATE:-0}" = "1" ]; then
    return 0
  fi
  _wm_floor=$1
  if [ "${_wm_floor}" -le 0 ]; then
    return 0
  fi
  _wm_said=0
  while :; do
    _wm_avail=$(mem_available_mb)
    if [ "${_wm_avail}" -ge "${_wm_floor}" ]; then
      return 0
    fi
    if [ "${_wm_said}" -eq 0 ]; then
      note "waiting for memory: ${_wm_avail} MiB available, need ${_wm_floor} MiB"
      _wm_said=1
    fi
    sleep "${POLL_INTERVAL}"
  done
}

# The pool is a readers-writer lock plus N counted slots:
#
#   normal     -- shared lock on the gate, then one numbered slot
#   exclusive  -- exclusive lock on the gate, no numbered slot needed
#
# so an exclusive operation waits for every normal one to drain, and needs no
# second code path to "reduce the slots to one".
acquire() {
  ensure_state
  [ -f "${SLOT_DIR}/gate" ] || : >"${SLOT_DIR}/gate"

  if external_load; then
    note "external build load detected -- taking the machine exclusively"
    exclusive=1
  fi

  exec 7>"${SLOT_DIR}/gate"
  if [ "${exclusive}" -eq 1 ]; then
    if ! flock -n -x 7; then
      if [ "${use_ration}" -eq 1 ]; then
        note "waiting for this repository's other heavy commands to finish (exclusive)"
      else
        note 'waiting for every slot to drain (exclusive)'
      fi
      flock -x 7
    fi
    if [ "${use_ration}" -eq 1 ]; then
      held_slot="r$$"
      return 0
    fi
    held_slot='exclusive'
    reclaim_orphaned_scope 'exclusive'
    wait_for_memory "${MIN_AVAIL_EXCLUSIVE_MB}"
    return 0
  fi

  if ! flock -n -s 7; then
    note 'waiting: an exclusive operation holds the machine'
    flock -s 7
  fi

  # Under rationd the gate is all this pool keeps -- so a worktree whose
  # branch still carries an older, slots-only coord.sh and this one stay out
  # of each other's --exclusive runs. Admission itself, memory included, is
  # rationd's, inside run_command.
  if [ "${use_ration}" -eq 1 ]; then
    held_slot="r$$"
    return 0
  fi

  _aq_said=0
  while :; do
    _aq_n=1
    while [ "${_aq_n}" -le "${SLOTS}" ]; do
      exec 8>"${SLOT_DIR}/slot.${_aq_n}"
      if flock -n -x 8; then
        held_slot=${_aq_n}
        # Before the memory gate, not after: an orphan's gigabytes are exactly
        # what would otherwise keep us waiting at it.
        reclaim_orphaned_scope "${_aq_n}"
        wait_for_memory "${MIN_AVAIL_MB}"
        return 0
      fi
      exec 8>&-
      _aq_n=$((_aq_n + 1))
    done
    if [ "${_aq_said}" -eq 0 ]; then
      note "waiting for a free slot (all ${SLOTS} in use)"
      _aq_said=1
    fi
    sleep "${POLL_INTERVAL}"
  done
}

run_command() {
  _rc_unit="${unit_prefix}-${held_slot}"
  _rc_max=${SCOPE_MEMORY_MAX}
  if [ "${exclusive}" -eq 1 ]; then
    _rc_max=${SCOPE_MEMORY_MAX_EXCLUSIVE}
  fi

  # Run through `env --` so a command written with leading VAR=value
  # assignments works. Those are shell syntax, not part of a command's argv, so
  # execing them directly fails with "Failed to find executable VAR=value" --
  # and prefixing a build with RUSTFLAGS/RUSTDOCFLAGS is far too common to make
  # callers rewrite it. With no assignments `env` is a transparent passthrough.
  set -- env -- "$@"
  if [ -n "${SCOPE_NICE}" ] && [ "${SCOPE_NICE}" != "0" ]; then
    set -- nice -n "${SCOPE_NICE}" "$@"
  fi

  _rc_scoped=0
  if [ "${USE_SCOPE}" = "1" ] && command -v systemd-run >/dev/null 2>&1; then
    _rc_scoped=1
  fi

  # Under rationd, `ration run` waits for admission and then runs the command,
  # holding the grant on its socket for exactly as long: a killed or crashed
  # command releases it with the connection. It runs *inside* the scope
  # (--own-scope registers the scope's cgroup), so rationd measures the whole
  # command there and counts its cargo's jobserver tokens against this grant
  # instead of twice. Waiting inside an already started scope costs nothing:
  # MemoryMax is a cap, not a reservation.
  if [ "${use_ration}" -eq 1 ]; then
    set -- -- "$@"
    if [ "${ration_family}" = 'git commit' ]; then
      for _rc_lock in ${RATION_COMMIT_LOCKS}; do
        set -- --lock "${_rc_lock}" "$@"
      done
    fi
    if [ -n "${RATION_MAX_WAIT}" ]; then
      set -- --max-wait "${RATION_MAX_WAIT}" "$@"
    fi
    _rc_cost=$(ration_cost)
    if [ -n "${_rc_cost}" ]; then
      set -- --cost "${_rc_cost}" "$@"
    fi
    if [ "${_rc_scoped}" -eq 1 ]; then
      set -- --own-scope "$@"
    fi
    set -- "${RATION_BIN}" run --repo "${common_dir}" \
      --binary "$(ration_binary)" \
      --label "coord $(agent_label "$(agent_id)"): ${_dh_label}" "$@"
  else
    # Make the kernel prefer the command over the agent when the whole
    # machine runs out of memory, as `ration run` does. Raising the value
    # needs no privilege, and a failure must not keep the command from running.
    # shellcheck disable=SC2016 # expanded by the inner sh
    set -- sh -c '{ echo 500 >/proc/self/oom_score_adj; } 2>/dev/null
exec "$@"' sh "$@"
  fi

  if [ "${_rc_scoped}" -ne 1 ]; then
    # fds 7 and 8 are closed for the child so a backgrounded grandchild can
    # never keep the slot held after we exit.
    "$@" 7>&- 8>&-
    return $?
  fi

  # A crashed predecessor can leave the unit name behind.
  systemctl --user reset-failed "${_rc_unit}.scope" >/dev/null 2>&1 || true

  # OOMPolicy=kill sets memory.oom.group: after an out-of-memory kill in the
  # scope, the kernel kills the whole command at once (exit 137). Without it,
  # it kills only the largest process.
  #
  # Optional properties are prepended in reverse, each as `-p value`, so the
  # final argv reads systemd-run ... -p A -p B -- command.
  set -- -- "$@"
  set -- -p "MemoryMax=${_rc_max}" "$@"
  if [ -n "${SCOPE_MEMORY_HIGH}" ]; then
    set -- -p "MemoryHigh=${SCOPE_MEMORY_HIGH}" "$@"
  fi
  if [ -n "${SCOPE_IO_WEIGHT}" ]; then
    set -- -p "IOWeight=${SCOPE_IO_WEIGHT}" "$@"
  fi
  if [ -n "${SCOPE_CPU_WEIGHT}" ]; then
    set -- -p "CPUWeight=${SCOPE_CPU_WEIGHT}" "$@"
  fi
  # --expand-environment=no is essential: by default systemd-run replaces
  # $NAME and ${NAME} in the command from its own environment, and with
  # nothing if they are unset there, before the command's own shell sees them.
  # `sh -c 'dir=build; rm -rf "${dir}/target"'` would remove /target.
  set -- systemd-run --user --scope --collect \
    --expand-environment=no -u "${_rc_unit}" \
    -p ManagedOOMMemoryPressure=kill -p OOMPolicy=kill "$@"
  "$@" 7>&- 8>&-
}

do_heavy() {
  _dh_label=$1
  shift
  with_lock do_register
  if ration_available; then
    use_ration=1
    set_ration_family "$@"
    if [ "${RATION_JOBSERVER}" = '1' ] && [ -w "${RATION_DEVICE}" ] &&
      [ -z "${CARGO_MAKEFLAGS:-}" ]; then
      CARGO_MAKEFLAGS="--jobserver-auth=fifo:${RATION_DEVICE}"
      export CARGO_MAKEFLAGS
    fi
  fi
  acquire
  trap release_slot EXIT INT TERM
  {
    printf 'agent=%s\n' "$(agent_id)"
    printf 'pid=%s\n' "$$"
    printf 'starttime=%s\n' "$(proc_starttime "$$" 2>/dev/null || echo '')"
    printf 'label=%s\n' "${_dh_label}"
    printf 'since=%s\n' "$(date -Is)"
  } >"${SLOT_DIR}/slot.${held_slot}.owner"

  _dh_status=0
  run_command "$@" || _dh_status=$?

  # Say a failure out loud. Callers routinely append `| tail -40` or `; grep
  # ...` to a wrapped build, and that discards the wrapper's status before the
  # shell ever reports it -- so the captured output is the only place a failure
  # can be seen reliably. This line is what makes it visible there.
  if [ "${_dh_status}" -ne 0 ]; then
    note "'${_dh_label}' exited ${_dh_status}"
  fi

  if [ "${use_ration}" -eq 1 ] && [ "${_dh_status}" -eq 75 ]; then
    note ''
    note "rationd did not admit the command within RATION_MAX_WAIT=${RATION_MAX_WAIT}:"
    note 'the machine is busy, which is not a failure of the command. Retry later,'
    note "or look at 'ration status' for what holds the budget and why."
  fi

  if [ "${_dh_status}" -eq 137 ]; then
    note ''
    note "the command was KILLED (exit 137) -- it exceeded MemoryMax=${_rc_max:-?},"
    note 'or systemd-oomd reclaimed its scope under machine-wide memory pressure.'
    note 'Your agent session was NOT affected: the kill was confined to the'
    note "transient scope ${unit_prefix}-${held_slot}.scope."
    note 'Confirm with:  journalctl -u systemd-oomd --since "5 min ago"'
    note 'Retry with --exclusive, or narrow the command (-p <crate>).'
  fi

  # `exit`, not `return`: `heavy` is a terminal command, so the wrapped
  # command's status *is* the script's. Returning it and leaving the rest to
  # errexit works, but reads as an accident of `set -e` rather than the
  # contract it is -- and `heavy` being transparent to the exit status is a
  # contract callers depend on.
  exit "${_dh_status}"
}

# --------------------------------------------------------------------------
# Reporting
# --------------------------------------------------------------------------

do_status() {
  # A subshell: under USE_RATION=1 an unavailable rationd dies, and status
  # should report that rather than stop.
  if (ration_available) 2>/dev/null; then
    echo "admission: rationd (the slots below only matter for worktrees whose"
    echo "           coord.sh predates it)"
    for _ds_owner in "${SLOT_DIR}"/slot.r*.owner; do
      [ -f "${_ds_owner}" ] || continue
      if ration_owner_alive "${_ds_owner}"; then
        echo "active:  $(agent_label "$(meta_get "${_ds_owner}" agent)") -- $(meta_get "${_ds_owner}" label) (since $(meta_get "${_ds_owner}" since))"
      else
        echo "ORPHAN:  $(agent_label "$(meta_get "${_ds_owner}" agent)") -- $(meta_get "${_ds_owner}" label): launcher gone, 'reap' stops it"
      fi
    done
    echo "machine-wide budget, grants and queue: '${RATION_BIN} status'"
    echo ''
  elif [ "${USE_RATION}" != '0' ]; then
    echo 'admission: slots (rationd unavailable)'
  fi
  echo "pool:   ${SLOT_DIR}  (${SLOTS} slot(s))"
  if external_load; then
    echo 'load:   EXTERNAL BUILD ACTIVE -- heavy commands run exclusively'
  fi
  echo "memory: $(mem_available_mb) MiB available"

  if exclusive_is_held; then
    _ds_owner="${SLOT_DIR}/slot.exclusive.owner"
    if [ -f "${_ds_owner}" ]; then
      echo "EXCLUSIVE: $(agent_label "$(meta_get "${_ds_owner}" agent)") -- $(meta_get "${_ds_owner}" label) (since $(meta_get "${_ds_owner}" since))"
    else
      echo 'EXCLUSIVE: held (the whole pool is reserved)'
    fi
    echo '           every numbered slot below is unavailable until it finishes'
  else
    rm -f "${SLOT_DIR}/slot.exclusive.owner"
  fi

  _ds_n=1
  while [ "${_ds_n}" -le "${SLOTS}" ]; do
    if slot_is_held "${_ds_n}"; then
      _ds_owner="${SLOT_DIR}/slot.${_ds_n}.owner"
      if [ -f "${_ds_owner}" ]; then
        echo "slot ${_ds_n}: HELD by $(agent_label "$(meta_get "${_ds_owner}" agent)") -- $(meta_get "${_ds_owner}" label) (since $(meta_get "${_ds_owner}" since))"
      else
        echo "slot ${_ds_n}: HELD"
      fi
    else
      echo "slot ${_ds_n}: free"
      rm -f "${SLOT_DIR}/slot.${_ds_n}.owner"
    fi
    _ds_n=$((_ds_n + 1))
  done

  echo ''
  if [ ! -d "${agents_dir}" ] || [ -z "$(ls -A "${agents_dir}" 2>/dev/null)" ]; then
    echo 'agents: none registered'
    return 0
  fi

  for _ds_dir in "${agents_dir}"/*; do
    [ -d "${_ds_dir}" ] || continue
    _ds_id=$(basename "${_ds_dir}")
    echo "agent $(agent_label "${_ds_id}")"
    echo "  worktree: $(agent_path "${_ds_id}")"
    echo "  branch:   $(meta_get "${_ds_dir}/meta" branch)"
    if [ -f "${_ds_dir}/claim" ]; then
      echo "  claim:    $(meta_get "${_ds_dir}/claim" task) [$(meta_get "${_ds_dir}/claim" subsystem)] since $(meta_get "${_ds_dir}/claim" since)"
      _ds_note=$(meta_get "${_ds_dir}/claim" note)
      [ -z "${_ds_note}" ] || echo "  note:     ${_ds_note}"
    else
      echo '  claim:    (idle)'
    fi
    if [ -f "${_ds_dir}/unmerged" ]; then
      echo "  unmerged: $(meta_get "${_ds_dir}/unmerged" commits) commit(s) vs $(meta_get "${_ds_dir}/unmerged" base)"
      _ds_paths=$(meta_get "${_ds_dir}/unmerged" paths)
      [ -z "${_ds_paths}" ] || echo "  touching: ${_ds_paths}"
    fi
  done
}

# --------------------------------------------------------------------------
# The PreToolUse hook
# --------------------------------------------------------------------------

# Reads the Claude Code hook payload on stdin and denies a heavy command that
# is not already wrapped. A hook cannot rewrite the command, and it cannot hold
# a lock past its own exit, so denying with an instruction is the only shape
# that actually serialises anything.
# Decide whether an already-wrapped command can skip its permission prompt.
# Prints "allow" or "ask". Silence is never allow: every path that cannot make
# sense of the payload prints "ask", so a parse this does not understand costs
# a prompt rather than granting one.
#
# Why a hook and not an allow-rule: permission rules match a command *prefix*,
# and the payload sits after `heavy [--exclusive] [--label "..."] --`. With a
# free-text label in between there is no prefix that admits `-- cargo build`
# while excluding `-- git commit`, and both shapes are in daily use.
hook_wrapped_verdict() {
  _hwv_cmd=$1

  # The wrapper has to be the first thing the command runs. The case that
  # reaches here matched `*coord.sh*heavy*`, which matches the wrapper ANYWHERE
  # in the string, and the payload is read from the first `--`; so without this
  # `rm -rf x && coord.sh heavy -- cargo build` would be approved on the
  # strength of a payload the rm is not part of. Only a leading env assignment
  # or `env` may come first, since neither runs anything itself.
  _hwv_lead=${_hwv_cmd}
  while :; do
    case "${_hwv_lead%% *}" in
    env | nice | ionice) ;;
    [A-Za-z_]*=*) ;;
    *) break ;;
    esac
    case "${_hwv_lead}" in
    *' '*) _hwv_lead=${_hwv_lead#* } ;;
    *) break ;;
    esac
  done
  case "${_hwv_lead%% *}" in
  coord.sh | */coord.sh) ;;
  *)
    printf 'ask\n'
    return
    ;;
  esac

  # The payload is everything after the wrapper's own `--`. Shortest-prefix
  # removal takes the *first* one, so a `cargo test -- --nocapture` keeps its
  # second `--` inside the payload where it belongs.
  case "${_hwv_cmd}" in
  *' -- '*) _hwv_payload=${_hwv_cmd#* -- } ;;
  *)
    # `heavy` with no `--` never runs anything; let the normal flow handle it.
    printf 'ask\n'
    return
    ;;
  esac

  # Command substitution runs a command this cannot see, in a position this
  # does not inspect: `cargo build \`rm -rf x\`` reads as a plain cargo build.
  # Nothing wrapped needs it, so refuse to judge a payload containing one.
  # SC2016 is a false positive: these are case *patterns* matching the literal
  # characters, not text to expand.
  # shellcheck disable=SC2016
  case "${_hwv_payload}" in
  *'`'* | *'$('*)
    printf 'ask\n'
    return
    ;;
  esac

  # Second layer: a veto word *anywhere* in the payload, not only at a command
  # head. The head check below trusts a split on shell operators, and a heredoc
  # or an odd quote can hide a command from that split; this does not care
  # where the word sits. Checked against every wrapped invocation on record it
  # refuses nothing the head check was going to allow, so the belt costs no
  # braces. Shells are exempt: `sh -c` is the documented way to wrap a
  # pipeline and is stepped over on purpose, so it is policed at head position
  # only. The boundaries keep a path like ~/git/x or a test named git_foo from
  # tripping it.
  _hwv_veto_re=$(printf '%s' "${WRAPPED_VETO}" | tr ' ' '\n' |
    grep -vxE 'sh|bash|zsh' | paste -sd'|' -)
  if printf '%s' "${_hwv_payload}" |
    grep -Eq "(^|[^[:alnum:]_/-])(${_hwv_veto_re})([^[:alnum:]_-]|\$)"; then
    printf 'ask\n'
    return
  fi

  printf '%s' "${_hwv_payload}" | awk -v allow="${WRAPPED_ALLOW_HEADS}" \
    -v veto="${WRAPPED_VETO}" '
    # A VAR=value in front of a command belongs to it. The value may be quoted
    # and contain spaces, so it cannot be dropped as "one whitespace token".
    function strip_assignments(s) {
      while (s ~ /^[A-Za-z_][A-Za-z0-9_]*=/) {
        if (!sub(/^[A-Za-z_][A-Za-z0-9_]*=('"'"'[^'"'"']*'"'"'|"[^"]*"|[^ \t]*)[ \t]*/, "", s)) break
      }
      return s
    }
    BEGIN {
      n = split(allow, A, " "); for (i = 1; i <= n; i++) ok[A[i]] = 1
      n = split(veto,  V, " "); for (i = 1; i <= n; i++) bad[V[i]] = 1
      verdict = "allow"; seen = 0
    }
    { buf = buf $0 "\n" }
    END {
      # Split on every operator that starts a new command. Everything left in a
      # piece is then argv, and its first word is a command head.
      s = buf
      gsub(/&&/, "\n", s); gsub(/\|\|/, "\n", s)
      gsub(/\|/, "\n", s); gsub(/;/, "\n", s)
      n = split(s, seg, "\n")
      for (i = 1; i <= n && verdict == "allow"; i++) {
        t = seg[i]
        gsub(/^[ \t]+|[ \t]+$/, "", t)
        if (t == "") continue

        # A redirect that leaves the tree is not something to run unattended.
        # `2>&1` lands here too and is fine: its target reads as "1".
        rest = t
        while (match(rest, />[ \t&]*[^ \t]+/)) {
          tgt = substr(rest, RSTART, RLENGTH)
          rest = substr(rest, RSTART + RLENGTH)
          sub(/^>[ \t&]*/, "", tgt)
          if (tgt ~ /^~/ || tgt ~ /\.\./ ||
              (tgt ~ /^\// && tgt !~ /^\/tmp\// && tgt != "/dev/null")) {
            verdict = "ask"; break
          }
        }
        if (verdict != "allow") break

        t = strip_assignments(t)
        # Step over transparent wrappers and judge what they actually run. A
        # pipeline or a redirect has to be handed to a shell explicitly, so
        # `sh -c` is one of them; its script was split into these same pieces
        # above, so only the opening quote is left to drop. `sh` without -c is
        # not a wrapper and stays vetoed.
        while (t ~ /^(timeout|env|nice|ionice)([ \t]|$)/ ||
               t ~ /^(sh|bash)[ \t]+-c([ \t]|$)/) {
          if (t ~ /^(sh|bash)[ \t]+-c([ \t]|$)/) {
            sub(/^(sh|bash)[ \t]+-c[ \t]*/, "", t)
            sub(/^['"'"'"]/, "", t)
          } else {
            sub(/^[^ \t]+[ \t]*/, "", t)
            while (t ~ /^(-|[0-9])/) sub(/^[^ \t]+[ \t]*/, "", t)
          }
          t = strip_assignments(t)
        }
        if (t == "") continue

        split(t, w, /[ \t]+/); h = w[1]; sub(/^.*\//, "", h)
        if (h in bad || !(h in ok)) { verdict = "ask"; break }
        seen++
      }
      # A payload that produced no command at all is not one to approve.
      if (seen == 0) verdict = "ask"
      print verdict
    }
  '
}

do_hook() {
  if [ "${ROADMAP_COORD_BYPASS:-0}" = "1" ]; then
    exit 0
  fi
  command -v jq >/dev/null 2>&1 || exit 0

  _dh_payload=$(cat)
  _dh_cmd=$(printf '%s' "${_dh_payload}" | jq -r '.tool_input.command // ""')
  [ -n "${_dh_cmd}" ] || exit 0

  # Already wrapped, or is the wrapper itself. A wrapped build is worth
  # approving outright -- it is the shape this script exists to encourage, and
  # leaving it to prompt is what makes an agent sit on `heavy -- cargo test`
  # all night. A wrapped `git commit` deliberately does not qualify.
  case "${_dh_cmd}" in
  *coord.sh*heavy*)
    if [ "$(hook_wrapped_verdict "${_dh_cmd}")" = 'allow' ]; then
      jq -n --arg reason 'Wrapped in the build coordinator; payload is a build command.' \
        '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "allow", permissionDecisionReason: $reason}}'
    fi
    exit 0
    ;;
  *ROADMAP_COORD_BYPASS=1*) exit 0 ;;
  esac

  if ! printf '%s' "${_dh_cmd}" | grep -Eq "${HEAVY_PATTERNS}"; then
    exit 0
  fi

  # Everything after `--` is an argv, not a shell command, so a pipeline or a
  # redirect has to be handed to a shell explicitly or its operators would be
  # passed to the program as literal arguments.
  # SC2016 is a false positive here: these are case *patterns* matching the
  # literal characters in the inspected command string, not text we want the
  # shell to expand -- a literal `$(` is precisely what we are looking for.
  # shellcheck disable=SC2016
  case "${_dh_cmd}" in
  *'|'* | *';'* | *'&'* | *'>'* | *'<'* | *'$('* | *'`'*)
    # `set -o pipefail` because the common shape here is `<build> 2>&1 | tail
    # -50`, and a pipeline reports its *last* command's status -- so without it
    # the wrapper faithfully passes through a 0 that means nothing.
    #
    # pipefail only rescues the status, though. The filter still throws the
    # rest of the log away, so an error above the window -- or a flake worth
    # re-reading rather than re-running -- is gone, and
    # pipeline_output_guard.sh rejects a build piped into tail or grep for
    # exactly that reason. Redirecting instead of piping is the shape both
    # hooks accept: it needs no pipefail (there is no pipeline), the status is
    # the build's own, and `tee` -- the other way to keep the log -- is on
    # WRAPPED_VETO below, so it would cost a prompt here.
    _dh_suggest="roadmap/coord.sh heavy -- sh -c 'set -o pipefail; <the command, quotes escaped>'"
    ;;
  *)
    _dh_suggest="roadmap/coord.sh heavy -- ${_dh_cmd}"
    ;;
  esac

  _dh_reason="This command is memory-heavy and several agents share this machine.
Run it through the coordinator so it takes a build slot and runs in its own
systemd scope (an OOM kill then loses the build, not your whole session):

  ${_dh_suggest}

Add --exclusive before the -- for a full or release build of the largest crate.
A leading VAR=value assignment is fine as-is. If you really must bypass, prefix
the command with ROADMAP_COORD_BYPASS=1.

Do not append '| tail' or '; grep' after the wrapper: the filter becomes the
shell's last command, so its exit status -- not the build's -- is what you get
back, and a failed build looks like a success. A filter also discards
everything it did not print, so an error above the window, or a flake worth
re-reading, can only be recovered by running the whole build again.

Redirect instead, then read the file. No pipeline means no lost status, the
log survives, and both this hook and pipeline_output_guard.sh accept it:

  roadmap/coord.sh heavy -- sh -c '<build> > \"\$LOG\" 2>&1'
  tail -40 \"\$LOG\""

  jq -n --arg reason "${_dh_reason}" \
    '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: $reason}}'
  exit 0
}

# --------------------------------------------------------------------------
# Command line
# --------------------------------------------------------------------------

usage() {
  cat <<'USAGE'
Usage: roadmap/coord.sh <command> [options]

  register                 record this worktree as an active agent
  status                   show every agent, its claim, and slot occupancy
  claim <id> [--subsystem L] [--note T]
                           claim a roadmap item for this worktree
  release                  drop this worktree's claim
  unmerged                 refresh this worktree's unmerged-work summary
  reap                     drop agents whose process is gone, and stop any
                           build whose launcher is gone but whose scope is not
  heavy [--label T] [--exclusive] -- <command...>
                           run a build/test/commit once rationd admits it
                           (or under the semaphore without rationd); exit 75
                           means RATION_MAX_WAIT ran out: busy, retry later
  hook-pretooluse          Claude Code PreToolUse hook (reads JSON on stdin)

Environment:
  ROADMAP_COORD_AGENT        override the agent id
  ROADMAP_COORD_SLOTS        override the slot count
  ROADMAP_COORD_NO_MEM_GATE  skip the free-memory floor
  ROADMAP_COORD_USE_SCOPE    0 to run without a systemd scope
  ROADMAP_COORD_USE_RATION   auto, 1 (require rationd) or 0 (slots only)
  ROADMAP_COORD_BYPASS       1 to make the hook allow anything
USAGE
}

[ $# -ge 1 ] || {
  usage
  exit 2
}

cmd=$1
shift

case "${cmd}" in
register)
  with_lock reap_dead
  with_lock do_register
  do_unmerged
  ;;
status)
  with_lock reap_dead
  do_unmerged 2>/dev/null || true
  do_status
  ;;
claim)
  [ $# -ge 1 ] || die 'claim wants a roadmap item id'
  claim_task=$1
  shift
  claim_subsystem=''
  claim_note=''
  while [ $# -gt 0 ]; do
    case "$1" in
    --subsystem)
      [ $# -ge 2 ] || die '--subsystem wants a value'
      claim_subsystem=$2
      shift 2
      ;;
    --note)
      [ $# -ge 2 ] || die '--note wants a value'
      claim_note=$2
      shift 2
      ;;
    *) die "unknown option '$1'" ;;
    esac
  done

  if located=$(locate_item "${claim_task}"); then
    claim_status=$(printf '%s' "${located}" | cut -f1)
    claim_path=$(printf '%s' "${located}" | cut -f2)
    case "${claim_status}" in
    done | wont-do | deferred)
      die "'${claim_task}' is in ${claim_status}/ -- not a claimable item"
      ;;
    esac
  else
    claim_status=''
    claim_path=''
  fi

  with_lock reap_dead
  with_lock do_register
  do_unmerged
  with_lock do_claim "${claim_task}" "${claim_subsystem}" "${claim_note}"
  note "claimed ${claim_task}"
  if [ -n "${claim_path}" ] && [ "${claim_status}" != 'in-progress' ]; then
    target=$(printf '%s' "${claim_path}" | sed 's|/[^/]*/|/in-progress/|')
    note "move it yourself when you start:  git mv ${claim_path} ${target}"
  fi
  ;;
release)
  with_lock do_release
  do_unmerged
  note 'claim released'
  ;;
unmerged)
  with_lock do_register
  do_unmerged
  ;;
reap)
  with_lock reap_dead
  sweep_orphaned_scopes
  ;;
heavy)
  heavy_label=''
  while [ $# -gt 0 ]; do
    case "$1" in
    --label)
      [ $# -ge 2 ] || die '--label wants a value'
      heavy_label=$2
      shift 2
      ;;
    --exclusive)
      exclusive=1
      shift
      ;;
    --)
      shift
      break
      ;;
    *) die "unknown option '$1' (did you forget the -- before the command?)" ;;
    esac
  done
  [ $# -ge 1 ] || die 'heavy wants a command after --'
  # Default the label to the first two words of the command. Keeping --label
  # optional matters for permission allow-lists: those match on a command
  # prefix, and a mandatory free-text label between `heavy` and the command
  # would make every wrapped invocation a different, unmatchable prefix.
  if [ -z "${heavy_label}" ]; then
    heavy_label=$(printf '%s %s' "${1:-}" "${2:-}" | sed 's/ *$//')
  fi
  do_heavy "${heavy_label}" "$@"
  ;;
hook-pretooluse)
  do_hook
  ;;
-h | --help | help)
  usage
  ;;
*)
  usage
  exit 2
  ;;
esac
