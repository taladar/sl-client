#!/bin/sh
# shellcheck disable=SC2016 # the commands quote variables on purpose: their
# inner shell must expand them, nothing else
# Regression suite for how coord.sh passes a heavy command to its systemd
# scope: the command must get its arguments exactly as given.
#
# systemd-run replaces $NAME and ${NAME} in the arguments from its own
# environment by default, and with nothing if they are unset there. With
# that, `heavy -- sh -c 'dir=build; rm -rf "${dir}/target"'` would remove
# /target. Run it after touching run_command:
#
#   sh roadmap/coord-scope-test.sh
#
# It builds a throwaway git repo around the coord.sh beside it and runs every
# command directly and through `heavy`, without rationd, so nothing ends up
# in its history. The output and the exit code must be the same. It needs
# a systemd user manager and is skipped without one.
set -eu

script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
[ -f "${script_dir}/coord.sh" ] || {
  echo "no coord.sh beside $0" >&2
  exit 2
}
if ! systemd-run --user --scope --collect --quiet -- true 2>/dev/null; then
  echo "skipped: no systemd user manager"
  exit 0
fi

work=$(mktemp -d)
trap 'rm -rf -- "${work}"' EXIT INT TERM
mkdir "${work}/roadmap"
cp "${script_dir}/coord.sh" "${work}/roadmap/coord.sh"
printf '%s\n' 'USE_SCOPE=1' 'USE_RATION=0' 'MIN_AVAIL_MB=0' \
  >"${work}/roadmap/coord.conf"
cd "${work}"
git init -q .

# not set here, so an expansion by systemd-run would leave nothing
unset dir name missing 2>/dev/null || true
# set here, so an expansion by systemd-run would use this value
outer='outer-value'
export outer

passed=0
failed=0
t() {
  want_code=0
  want=$("$@" 2>&1) || want_code=$?
  got_code=0
  sh roadmap/coord.sh heavy -- "$@" >out 2>/dev/null || got_code=$?
  got=$(cat out)
  if [ "${got}" = "${want}" ] && [ "${got_code}" -eq "${want_code}" ]; then
    echo "  ok    ${want} (exit ${want_code})"
    passed=$((passed + 1))
  else
    echo "  FAIL  got '${got}' (exit ${got_code}), want '${want}' (exit ${want_code}), for: $*"
    failed=$((failed + 1))
  fi
}

# the dangerous one: a variable the inner shell sets itself
t sh -c 'dir=build; echo "would remove ${dir}/target"'
t sh -c 'for name in a b; do printf "%s " "${name}" "$name"; done'
t sh -c 'outer=inner-value; echo "${outer}"'
t sh -c 'echo "${missing-default} ${missing:+set}."'

# plain arguments, without a shell that could expand them
t printf '[%s]' '$dir' '${dir}' 'a${name}b' '$$' '$outer' '%h' 'a  b' '' '\n'

# what the inner shell gets from outside
t sh -c 'echo "${outer} $1 $#"' x 'one two' '$dir'
t sh -c 'exit 7'

echo ''
echo "${passed} passed, ${failed} failed"
[ "${failed}" -eq 0 ]
