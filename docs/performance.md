# Backend performance benchmarks

Helm's backend benchmarks are ignored Rust integration tests, so routine test runs
remain fast and deterministic. They use stable Rust, the existing workspace
dependencies, synthetic inputs, and temporary files only. No provider, network
service, real user repository, or application data is involved.

## Run

From the repository root, run the complete release-mode suite with one command:

```sh
nix develop -c bash scripts/benchmarks/run.sh
```

The script prints the host/toolchain information and invokes:

```sh
cargo test --locked --release -p helm-core -p helm-db --test performance -- --ignored --nocapture
```

The two ignored tests are also selectable separately with that command's package
filter. Normal `cargo test --workspace --locked` does not run them.

## What is measured

`crates/helm-db/tests/performance.rs` constructs JSON session snapshots with
100, 1,000, and 10,000 transcript entries. Each entry is a deterministic,
alternating user/assistant message of similar size. It measures `serde_json`
serialization and deserialization; an additional 1 MiB tool output; empty
SQLite schema startup; `Store::save` enqueue latency; durable completion latency
for `SessionStore::checkpoint`; and `Store::open` restoration from saved history
at each message count.

`crates/helm-core/tests/performance.rs` measures navigation search and selection
in 100 projects with 100 threads each, `git::Repository::load` against a
throwaway repository containing 2,000 untracked files, the existing source
preview path on a 2 MiB file, and the existing Git patch path on a 512 KiB
modified file (about a 1 MiB resulting patch). All Git data lives in temporary
repositories and is removed when the test ends.

Each operation is timed with `std::time::Instant`; the output gives the middle
sorted sample as the median (upper middle for an even sample count), nearest-rank
p95, minimum, and maximum. No warm-up samples are discarded. At these small
sample counts p95 is often the maximum (it is the maximum for seven samples).
Small in-memory operations use seven samples (or five for the 1 MiB tool output);
Git status and patch use seven samples, source preview 15, navigation search 15,
selection 1,000, save enqueue 20, durable checkpoints three, and
startup/restoration seven. Fixture creation and initial database population are
outside the timed interval. Save enqueue uses snapshots cloned before timing.
Checkpoint timing includes cloning the snapshot into the checkpoint call,
waiting for the worker, and receiving its success receipt. Restoration timing
includes opening the SQLite connection, reading and deserializing the stored
snapshot, and starting/dropping the store worker. The empty-startup case creates
a new database file and includes schema creation. No custom SQLite pragmas are
configured by the benchmark.

On Linux, each benchmark process also reports `/proc/self/status` `VmHWM`, the
process lifetime peak resident set size. This is a process-wide high-water mark,
not per-operation allocation or an attribution to one fixture; it does not
include the separately spawned Git child processes. Other platforms print that
the metric is unavailable.

## Captured run

The table below is the final release run on 2026-12-24 at 22:56 +05:45 in the
provided Nix development shell:

- Linux 6.18.68, x86-64, Intel Core i5-1155G7, 8 logical CPUs, host memory 15.4 GiB
- rustc 1.100.1, cargo 1.100.1, Git 2.56.1
- Release profile, locked dependencies, local temporary filesystem
- Times are medians in milliseconds; p95 is also shown. This is one run, not a
  cross-machine baseline.

| Workload | Samples | Median | p95 | Input/result size |
| --- | ---: | ---: | ---: | --- |
| Session serialize, 100 messages | 7 | 0.0154 ms | 0.0240 ms | 11,766 JSON bytes |
| Session deserialize, 100 messages | 7 | 0.0447 ms | 0.0808 ms | 11,766 JSON bytes |
| Session serialize, 1,000 messages | 7 | 0.1352 ms | 3.1661 ms | 110,316 JSON bytes |
| Session deserialize, 1,000 messages | 7 | 0.3997 ms | 3.6847 ms | 110,316 JSON bytes |
| Session serialize, 10,000 messages | 7 | 2.2546 ms | 6.7827 ms | 1,095,816 JSON bytes |
| Session deserialize, 10,000 messages | 7 | 4.5752 ms | 11.3755 ms | 1,095,816 JSON bytes |
| Session serialize, 1 MiB tool output | 5 | 0.6604 ms | 1.3746 ms | 1,060,452 JSON bytes |
| Session deserialize, 1 MiB tool output | 5 | 0.4227 ms | 0.5475 ms | 1,060,452 JSON bytes |
| Empty SQLite startup + schema | 7 | 58.708 ms | 159.071 ms | New empty database file |
| `Store::save` enqueue, 100 messages | 20 | 0.0056 ms | 0.0066 ms | Snapshot cloned before timing |
| Durable checkpoint, 100 messages | 3 | 597.046 ms | 963.816 ms | 11.8 KiB snapshot |
| Restore, 100 messages | 7 | 2.943 ms | 7.196 ms | Saved snapshot |
| `Store::save` enqueue, 1,000 messages | 20 | 0.0618 ms | 0.0831 ms | Snapshot cloned before timing |
| Durable checkpoint, 1,000 messages | 3 | 115.902 ms | 116.578 ms | 110 KiB snapshot |
| Restore, 1,000 messages | 7 | 3.339 ms | 6.083 ms | Saved snapshot |
| `Store::save` enqueue, 10,000 messages | 20 | 0.6978 ms | 1.2896 ms | Snapshot cloned before timing |
| Durable checkpoint, 10,000 messages | 3 | 270.832 ms | 272.322 ms | 1.10 MiB snapshot |
| Restore, 10,000 messages | 7 | 8.441 ms | 16.007 ms | Saved snapshot |
| Navigation search | 15 | 3.991 ms | 14.222 ms | 100 projects / 10,000 threads |
| Navigation select + resolve | 1,000 | 0.000037 ms | 0.000058 ms | Same workspace, no UI rendering |
| Git status/load | 7 | 21.572 ms | 44.596 ms | 2,000 untracked files |
| Source preview | 15 | 0.8065 ms | 3.2986 ms | 2 MiB file |
| Git patch preview | 7 | 15.344 ms | 90.901 ms | 512 KiB modified source; 1,048,967-byte patch |

Linux process `VmHWM` was 12,368 KiB for the core navigation/Git test and
55,596 KiB for the database/session test. The larger value is the lifetime peak
across all its fixture creation and benchmarks, not the incremental memory cost
of a 10,000-message restore.

A previous successful run on the same host produced materially different values:
for example, navigation search was 0.443 ms, empty database startup was
652.679 ms, and the 100-message durable checkpoint was 180.495 ms. This final
run measured 3.991 ms, 58.708 ms, and 597.046 ms for those workloads. The
benchmarks do not identify the cause of this variation; host scheduling, storage
state, and small sample counts are possible influences, not verified diagnoses.
Treat these numbers as captured observations, not a performance guarantee.
Repeat several runs on an idle, representative deployment filesystem before
making decisions from absolute values.

## Interpretation and follow-up

Five measured cost centers stand out in the final run:

1. **Durable checkpoint completion.** The 100-message median was 597 ms
   (963.816 ms p95), and the 10,000-message median was 270.832 ms. The current
   store worker coalesces snapshots with a 90 ms wait, so these end-to-end
   figures include queue/worker scheduling behavior as well as serialization
   and SQLite writing; they are not raw SQLite disk latency. The 100-message
   result exceeded the 10,000-message result, demonstrating noise in this run.
   Consider letting an explicit durable checkpoint wake/flush immediately
   instead of waiting through the save coalescing interval. Profile serialization
   and filesystem sync separately before changing persistence semantics.
2. **Large Git patch preview.** The 1,048,967-byte patch took 15.344 ms median
   and 90.901 ms p95. This includes launching Git, generating/reading the
   bounded patch, and producing the `String`. Keep the size cap; consider caching
   an unchanged preview or incrementally requesting/rendering large hunks if UI
   profiling shows repeated preview generation is visible.
3. **Git status/load for 2,000 untracked files.** Median was 21.572 ms and p95
   44.596 ms. The measured call includes repository status, two diff-stat calls,
   file-list generation, and subprocess handling. Count child Git invocations
   and filesystem enumeration costs, then evaluate safely combining/reusing
   results rather than guessing which dominates.
4. **Empty database startup and schema initialization.** Median was 58.708 ms
   and p95 159.071 ms in the final run, versus 652.679 ms in the preceding run.
   Profile connection open, schema/migration work, thread startup, and temporary
   filesystem behavior separately; if confirmed as a repeatable startup cost,
   avoid unnecessary per-open schema work and defer nonessential startup work.
5. **Long-history operations.** Restoring 10,000 messages took 8.441 ms median
   (16.007 ms p95); JSON deserialization alone took 4.575 ms. Serialization rose
   from 15 microseconds at 100 entries to 2.255 ms at 10,000, and deserialization
   from 45 microseconds to 4.575 ms. The data volume scales from 11.8 KiB to
   1.10 MiB. Compare full-snapshot JSON with incremental or normalized history
   storage if realistic histories grow much further, preserving atomic recovery
   semantics.

Navigation search across the 10,000-thread workspace was 3.991 ms median and
14.222 ms p95. If repeated typing makes that visible, avoid lowercasing and
sorting every title on each query by using normalized search keys or an index.
The navigation selector result is only core index/state work and is not an
end-to-end UI measurement. The Git timings include process startup and are
specific to this local filesystem. Checkpoint and cold-start counts are small;
repeat on the intended deployment filesystem before making a change. The
10,000-entry fixture uses short, similarly sized messages; tool output is a
separate 1 MiB case. These synthetic results are not promises for provider,
rendering, real-repository, or production-disk workloads.
