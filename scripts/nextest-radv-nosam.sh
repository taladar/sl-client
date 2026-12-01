#!/usr/bin/env bash
# nextest setup script (`.config/nextest.toml`): have RADV, Mesa's Vulkan driver
# for AMD GPUs, keep the tests' command buffers in system memory. Other drivers
# do not read the variable, and a RADV_PERFTEST that is already set, even to
# nothing, is left alone: `RADV_PERFTEST= cargo nextest run` tests with RADV's
# own choice.
#
# Without Resizable BAR the CPU reaches only 256 MiB of the VRAM. RADV puts a
# process's command buffers there until that process has half of it allocated,
# and does not count other processes. Beside another viewer it filled up, the
# kernel spent several times the CPU time on allocations and submissions, and
# a GPU test was stopped at its 360 s limit (roadmap
# `test-gpu-tier-timeout-margin`). The frames the matrix and readback tests read
# are the same either way, to within 1/255.
set -euo pipefail

if [[ -z "${RADV_PERFTEST+set}" ]]; then
  echo "RADV_PERFTEST=nosam" >>"${NEXTEST_ENV}"
fi
