---
name: real-boundary
description: Verify OS, TTY, service, schema-migration, and time-window seams against their real runtime boundaries instead of mocks or host-OS assumptions.
---

# Real-Boundary Verification

Mocks, unit tests, and host-OS dry runs hide the exact failure modes that break systems in production: TTY process-group stops, BSD vs. GNU flag divergence, exposed network binds, unbounded disk growth, invalid macOS code signatures, and stale time-window filters. Exercise the real boundary before declaring done.

## 1. Interactive CLIs and TUIs inside a real PTY

Pipes (`stdout=PIPE`) disable TTY detection, line discipline, and job-control signals. Always test interactive CLIs and TUIs inside a real allocated PTY (`pty.openpty()` in Python, `openpty(3)`, or `hc`):

- **Foreground TTY ownership:** confirm `isatty(0) == 1` and `tcgetpgrp(0) == getpgrp()` inside the spawned child. Wrapper processes that call `setpgid`/`process_group(0)` without `tcsetpgrp` cause silent hangs on `SIGTTIN`/`SIGTTOU`.
- **Render, input, and clean exit:** drive real keystrokes over the PTY master fd, assert visible output (accounting for ANSI escape codes and terminal width), send EOF (`\x04`) or `SIGINT` (`\x03`) / `SIGTERM`, and assert the child exits promptly with the expected status and leaves zero orphaned background processes or corrupted terminal state (`stty sane`).
- **Zero `SIGTTIN`/`SIGTTOU` stops:** verify `WIFSTOPPED` never triggers while reading stdin or writing to the TTY.

## 2. OS and bootstrap scripts under target userland semantics

macOS ships BSD userland (`sed -i ''`, `rm`, `stat -f`, `date -r`); Linux servers ship GNU coreutils and systemd. Never validate Linux provisioning scripts solely on macOS:

- **Target container or VM execution:** run shell/cloud-init/bootstrap scripts inside a real target Linux container or VM matching the deployment distro and init assumptions.
- **Tool semantics:** verify destructive/file-ops semantics explicitly (e.g. GNU `shred -u` overwrites and truncates regular files vs. BSD `rm -P`/plain `rm`; `sed -i` vs. `sed -i ''`; `install -D` missing on BSD).
- **Systemd socket activation:** when altering SSH or socket-activated daemons on modern Ubuntu/Debian, verify `systemd` drop-ins cover **`ssh.socket`** (including `ListenStream=` reset before new port/bind) rather than editing only `sshd_config` or `ssh.service`, and verify with `systemd-analyze verify` + `ss -tlnp`.

## 3. Services, appliances, and binary installs

- **Loopback / tailnet bind guards:** inspect live listening sockets (`ss -tlnp` / `lsof -nP -iTCP -sTCP:LISTEN`) to prove internal services bind only to `127.0.0.1`, `::1`, or the explicit tailnet interface—never unintended `0.0.0.0`/`[::]`.
- **Bounded log and disk growth:** verify log rotation, journald size caps, cache eviction, or WAL truncation bounds exist and hold under repeated writes rather than growing unboundedly.
- **macOS binary install & ad-hoc signature:** overwriting a running or previously executed Mach-O binary in place triggers `SIGKILL` (`Code Signature Invalid`) on Apple Silicon. Always install by unlinking first, copying with mode, and ad-hoc signing:
  ```sh
  rm -f ~/.local/bin/<bin> && install -m 0755 target/release/<bin> ~/.local/bin/<bin> && codesign -f -s - ~/.local/bin/<bin>
  ```
  Then execute the installed path directly (not `./target/release/...`) to confirm launch succeeds.

## 4. Schema migrations

A migration that applies once proves nothing about its way back. Before closing, run `up -> down -> up` live on a disposable database of the target engine and version, seeded with rows that predate the migration. SQLite never stands in for Postgres or MySQL:

- **Snapshot from the catalog:** dump columns (type, nullability, default, collation), constraints, and indexes from the live engine before the first `up`, after it, after `down`, and after the second `up`. ORM models and generated SQL are not evidence.
- **Compare both ways:** `down` restores the original schema and rows, and the second `up` yields columns, constraints, indexes, and data invariants (row counts, foreign keys, backfilled values) identical to the first.
- **Name any loss:** if `down` must drop data, state exactly which columns or rows in the handoff receipt.

## 5. Data and time-window views

Default dashboards and queries often silently filter to recent slices (e.g. last `24h` or `72h`), masking pagination, archival, and timezone bugs:

- **Outside-window records:** seed records strictly older than the default window (`>72h`) alongside current records and verify explicit filter expansion/scrollback surfaces them without silently dropping or mis-sorting.
- **Empty and boundary timestamps:** test `0` matching rows (distinguishing "empty" from "query failed"), exact inclusive/exclusive window boundaries (`t == start`, `t == end`), DST/UTC offsets, and clock skew.
- **Clean up test fixtures** and report exact commands, target OS/runtime, and observed outputs in the handoff receipt.
