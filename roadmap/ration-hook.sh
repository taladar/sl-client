#!/bin/sh
# Claude Code PreToolUse hook: heavy commands run through rationd.
#
# Several agents and the user share this machine, and compiling, linking,
# testing and committing a large workspace are memory-hungry enough that two
# at once can exhaust it. rationd, the machine-wide resource broker, admits a
# command once the CPU, memory, I/O and GPU it is projected to need -- from the
# measured history of earlier runs of the same command family -- are free:
#
#   ration run --scope -- cargo build --release -p some-crate
#
# `--scope` matters as much as the admission. systemd-oomd kills whole
# cgroups, so a build started straight from an agent's terminal shares that
# terminal's scope, and killing the memory hog kills the agent with it. In its
# own scope the build is the only casualty (exit 137), and rationd measures
# exactly the command's own use for the next projection.
#
# This hook denies a heavy command (HEAVY_PATTERNS) that is not wrapped that
# way, and approves a wrapped one without a prompt when everything it runs is a
# build or a text filter (WRAPPED_ALLOW_HEADS), so that wrapping is cheaper for
# an agent than not wrapping. A hook cannot rewrite the command, so denying
# with the wrapped form is the only shape that works.
#
# Install it as roadmap/ration-hook.sh and register it in the committed
# .claude/settings.json:
#
#   "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command",
#     "command": "\"$CLAUDE_PROJECT_DIR\"/roadmap/ration-hook.sh",
#     "timeout": 10}]}]
#
# Per-repo values go in roadmap/ration-hook.conf (sourced as shell, optional).
# RATION_HOOK_BYPASS=1, in the environment or in front of the command, skips
# the check.
set -eu

# Extended regex of commands considered heavy. `git commit` is here because a
# pre-commit hook typically runs the whole build and test suite, so committing
# *is* a build. `git push` is network-bound and deliberately absent.
HEAVY_PATTERNS='(^|[;&|[:space:]])(cargo|git[[:space:]]+commit|make|ninja)([[:space:]]|$)'
# Command heads approved without a prompt inside the wrapper. An allow-list of
# *heads*, not a pattern over the whole string, so a new verb has to be added
# on purpose. Keep it in step with HEAVY_PATTERNS: a build named there but
# missing here is one an agent must wrap *and* then sit at a prompt for. The
# tail of the list is the text filters a build line ends in. Anything
# unrecognised -- including anything this cannot parse -- falls through to a
# normal prompt.
WRAPPED_ALLOW_HEADS='cargo make ninja rumdl typos mdbook shellcheck set cd pwd true echo printf cat tail head grep rg wc sort uniq cut date sleep'
# Outranks the allow-list, and applied twice: at command-head position, where
# it covers the wrappers stepped over below so `timeout 60 rm -rf x` cannot
# slip past as a `timeout`, and again against the payload as flat text, where
# it catches a word the operator-split failed to expose as a head at all.
# `git` is here whole: a commit is heavy, so it *is* wrapped, and committing is
# the one step in a build worth a human glance. The rest publish, delete or
# reach the network. Shell names are head-only -- see wrapped_verdict.
WRAPPED_VETO='git rm mv cp ln install mkdir rmdir chmod chown dd curl wget ssh scp rsync sudo systemctl pkill kill xargs find sed awk tee python python3 sh bash zsh perl ruby node'

script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
if [ -f "${script_dir}/ration-hook.conf" ]; then
  # shellcheck source=/dev/null
  . "${script_dir}/ration-hook.conf"
fi

# Prints "allow" or "ask" for a command already wrapped in `ration run`.
# Silence is never allow: every path that cannot make sense of the command
# prints "ask", so a parse this does not understand costs a prompt rather
# than granting one.
#
# Why a hook and not an allow-rule: permission rules match a command *prefix*,
# and the payload sits after `ration run [options] --`. With free-text options
# (`--purpose`, `--label`) in between there is no prefix that admits
# `-- cargo build` while excluding `-- git commit`.
wrapped_verdict() {
  _wv_cmd=$1

  # The wrapper has to be the first thing the command runs, or
  # `rm -rf x && ration run --scope -- cargo build` would be approved on the
  # strength of a payload the rm is not part of. Only a leading env
  # assignment or `env` may come first, since neither runs anything itself.
  _wv_lead=$(strip_lead "${_wv_cmd}")
  case "${_wv_lead}" in
  'ration run '*) ;;
  *)
    printf 'ask\n'
    return
    ;;
  esac

  # The payload is everything after the wrapper's own `--`. Shortest-prefix
  # removal takes the *first* one, so a `cargo test -- --nocapture` keeps its
  # second `--` inside the payload where it belongs.
  case "${_wv_cmd}" in
  *' -- '*) _wv_payload=${_wv_cmd#* -- } ;;
  *)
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
  case "${_wv_payload}" in
  *'`'* | *'$('*)
    printf 'ask\n'
    return
    ;;
  esac

  # Second layer: a veto word *anywhere* in the payload, not only at a command
  # head. The head check below trusts a split on shell operators, and a heredoc
  # or an odd quote can hide a command from that split; this does not care
  # where the word sits. Shells are exempt: `sh -c` is the documented way to
  # wrap a pipeline and is stepped over on purpose, so it is policed at head
  # position only. The boundaries keep a path like ~/git/x or a test named
  # git_foo from tripping it.
  _wv_veto_re=$(printf '%s' "${WRAPPED_VETO}" | tr ' ' '\n' |
    grep -vxE 'sh|bash|zsh' | paste -sd'|' -)
  if printf '%s' "${_wv_payload}" |
    grep -Eq "(^|[^[:alnum:]_/-])(${_wv_veto_re})([^[:alnum:]_-]|\$)"; then
    printf 'ask\n'
    return
  fi

  printf '%s' "${_wv_payload}" | awk -v allow="${WRAPPED_ALLOW_HEADS}" \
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

# The command with leading `VAR=value` words and `env`/`nice`/`ionice` heads
# removed, which run nothing themselves.
strip_lead() {
  _sl_lead=$1
  while :; do
    case "${_sl_lead%% *}" in
    env | nice | ionice) ;;
    [A-Za-z_]*=*) ;;
    *) break ;;
    esac
    case "${_sl_lead}" in
    *' '*) _sl_lead=${_sl_lead#* } ;;
    *) break ;;
    esac
  done
  printf '%s\n' "${_sl_lead}"
}

# Prints the hook's decision as Claude Code reads it.
decide() {
  jq -n --arg decision "$1" --arg reason "$2" \
    '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: $decision, permissionDecisionReason: $reason}}'
}

main() {
  if [ "${RATION_HOOK_BYPASS:-0}" = "1" ]; then
    exit 0
  fi
  command -v jq >/dev/null 2>&1 || exit 0

  _m_cmd=$(jq -r '.tool_input.command // ""')
  [ -n "${_m_cmd}" ] || exit 0

  case "${_m_cmd}" in
  *RATION_HOOK_BYPASS=1*) exit 0 ;;
  esac

  # Already wrapped. A wrapped build is worth approving outright -- it is the
  # shape this hook exists to encourage, and leaving it to prompt is what
  # makes an agent sit on a wrapped `cargo test` all night. A wrapped
  # `git commit` deliberately does not qualify.
  case "$(strip_lead "${_m_cmd}")" in
  'ration run '*)
    _m_options=${_m_cmd%% -- *}
    case "${_m_options} " in
    *' --scope '* | *' --own-scope '*) ;;
    *)
      decide deny "Add --scope to 'ration run' (before its --): without its own
systemd scope an OOM kill of the command takes this whole session down with
it, and rationd cannot measure the command's own use."
      exit 0
      ;;
    esac
    if [ "$(wrapped_verdict "${_m_cmd}")" = 'allow' ]; then
      decide allow 'Admitted by rationd in its own scope; the payload is a build command.'
    fi
    exit 0
    ;;
  # The wrapper behind something else: no opinion, so a person looks at it
  # (wrapped_verdict explains why it must not be approved).
  *'ration run '*) exit 0 ;;
  esac

  if ! printf '%s' "${_m_cmd}" | grep -Eq "${HEAVY_PATTERNS}"; then
    exit 0
  fi

  # Everything after `--` is an argv, not a shell command, so a pipeline or a
  # redirect has to be handed to a shell explicitly or its operators would be
  # passed to the program as literal arguments.
  # SC2016 is a false positive here: these are case *patterns* matching the
  # literal characters in the inspected command string.
  # shellcheck disable=SC2016
  case "${_m_cmd}" in
  *'|'* | *';'* | *'&'* | *'>'* | *'<'* | *'$('* | *'`'*)
    _m_suggest="ration run --scope -- sh -c '<the command, quotes escaped>'"
    ;;
  *)
    _m_suggest="ration run --scope -- ${_m_cmd}"
    ;;
  esac

  decide deny "This command is memory-heavy and several agents share this
machine. Run it through rationd, which admits it once the resources its earlier
runs measured are free, in its own systemd scope (an OOM kill then loses the
command, not your whole session):

  ${_m_suggest}

A leading VAR=value assignment is fine as-is. To run in a claimed working copy
add --chdir <resource>; to hold a named resource meanwhile, --lock <resource>.
If you really must bypass, prefix the command with RATION_HOOK_BYPASS=1.

Do not pipe the output into tail or grep: the filter's exit status, not the
command's, is what you get back, and everything it did not print is gone.
Redirect instead, then read the file:

  ration run --scope -- sh -c '<command> > \"\$LOG\" 2>&1'
  tail -40 \"\$LOG\""
}

main "$@"
