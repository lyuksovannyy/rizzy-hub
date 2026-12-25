#!/bin/sh
# Rizzy Hub sample. Read-only: how busy and how full this machine is, and what its containers do.
#   sample.sh <podman|docker> <info template that prints the engine's storage directory>
# Output: one line per fact, tab-separated, the kind first. Unknown lines are skipped by the reader.
set -u
ENGINE=$1
STORAGE=$2
TAB=$(printf '\t')

# A hanging engine must not make the whole machine look dead.
if command -v timeout >/dev/null 2>&1; then
    engine() { timeout 15 "$ENGINE" "$@"; }
else
    engine() { "$ENGINE" "$@"; }
fi

cpu() { awk '$1 == "cpu" { total = 0; for (i = 2; i <= 9; i++) total += $i; printf "cpu\t%.0f\t%.0f\n", total, $5 + $6; exit }' /proc/stat; }
disk() { df -Pk "$1" 2>/dev/null | awk 'NR > 1 { printf "disk\t%.0f\t%.0f\t%s\n", $(NF - 3) * 1024, $(NF - 2) * 1024, $NF; exit }'; }

cpu
awk '
    $1 == "MemTotal:" { total = $2 }
    $1 == "MemFree:" { free = $2 }
    $1 == "MemAvailable:" { available = $2 }
    END { printf "memory\t%.0f\t%.0f\n", total * 1024, (available == "" ? free : available) * 1024 }
' /proc/meminfo
disk /

if storage=$(engine info --format "$STORAGE" 2>/dev/null) && [ -n "$storage" ]; then
    disk "$storage"
fi

if listed=$(engine ps --all --no-trunc --format "ps${TAB}{{.Names}}${TAB}{{.State}}${TAB}{{.Status}}" 2>&1); then
    echo "engine${TAB}ok"
    [ -z "$listed" ] || printf '%s\n' "$listed"
    ids=$(engine ps --all --quiet 2>/dev/null)
    # Word splitting is wanted: container IDs are hex. One that is gone by now only leaves its line
    # out, and so does one the engine was too slow to tell about: the reader tells them from the rest.
    # shellcheck disable=SC2086
    [ -z "$ids" ] || engine inspect --type container --format "inspect${TAB}{{.Name}}${TAB}{{.State.ExitCode}}${TAB}{{.HostConfig.RestartPolicy.Name}}${TAB}{{.RestartCount}}${TAB}{{index .Config.Labels \"rizzy.stack\"}}${TAB}{{index .Config.Labels \"rizzy.database\"}}" $ids 2>/dev/null
else
    printf 'engine\terror\t%s\n' "$(printf '%s' "$listed" | tr '\n\t' '  ' | cut -c 1-300)"
fi

# The second look at the CPU: busy time is the difference between the two...
sleep 1
cpu
exit 0
