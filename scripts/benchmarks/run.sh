#!/usr/bin/env bash
set -euo pipefail

printf '%s\n' '=== Helm backend benchmark environment ==='
printf 'date: '
date -Is
printf 'kernel: '
uname -srmo
printf 'rustc: '
rustc --version
printf 'cargo: '
cargo --version
printf 'git: '
git --version
printf 'logical CPUs: '
getconf _NPROCESSORS_ONLN
if [[ -r /proc/cpuinfo ]]; then
  awk -F: '/^model name/ { sub(/^[[:space:]]+/, "", $2); print "CPU model: " $2; exit }' /proc/cpuinfo
fi
if [[ -r /proc/meminfo ]]; then
  awk '/^MemTotal:/ { printf "host memory: %.1f GiB\n", $2 / 1048576 }' /proc/meminfo
fi
printf '%s\n' '=== Release benchmarks ==='
cargo test --locked --release -p helm-core -p helm-db --test performance -- --ignored --nocapture
