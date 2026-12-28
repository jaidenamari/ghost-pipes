---
name: perf-audit
description: "Evidence-first performance audit of per-lane tail latency, event-loop and pool blocking, database connection math, hot-table DDL, reverse-proxy health checks, and query or cache growth, where every finding carries a measurement or is dropped."
---

# Performance Audit

A performance finding is a measured cost, a mechanism that explains it, and a prediction the fix must meet. Code that merely looks slow is a hypothesis.

## 1. Evidence protocol

1. **Split by lane before measuring:** route and method, cache hit or miss, job type, tenant size. Report count, error rate, `p50`, `p95`, and `p99` per lane. A global average hides the one lane that is on fire.
2. **Keep percentiles honest:** never average them across replicas; merge histograms. A `p99` from 200 requests rests on two samples. Count timeouts and errors as latency, not as missing data. Use open-loop load, since a client that waits for each reply stops sending exactly when the server stalls.
3. **Decompose the slow lane:** queue wait + own CPU + each downstream call. Optimize the largest term.
4. **Predict, change one thing, re-measure** with the same workload, data size, and warm or cold state. A fix that misses its prediction means the mechanism is wrong.
5. **Refute it:** rule out the load generator, network, garbage collection, CPU throttling, and noisy neighbors. Label each finding `measured`, `unproven`, or `refuted`.

Measure on a disposable stack with production-like row counts. Never load-test or run DDL against production without authorization.

## 2. Event-loop and thread-pool blocking

- One synchronous call stalls every request on that loop. Hunt sync file, crypto, and compression calls, large JSON bodies, backtracking regexes, and blocking drivers or `time.sleep` inside `async def`.
- Shared pools hide the same stall. Node runs file I/O, `dns.lookup`, and async crypto on four libuv threads by default; Python's `to_thread` uses one bounded default executor. A pool task that waits on another task in the same pool can deadlock it.
- Runtimes may size pools from host cores while the container has a smaller quota. Check CPU throttling counters before blaming code.
- **Probe:** drive the suspect lane while timing a trivial health lane in the same process. If the health lane's `p99` rises, the lanes share a blocked resource. Confirm with event-loop delay or a stack profile.

## 3. Database connection math

Pools are per process, so the product is what reaches the server:

```text
peak = replicas * workers_per_replica * (pool_size + max_overflow)
require: peak + jobs + migrations + admin reserve < max_connections
```

- Use the replica count **during a rolling deploy**, when old and new run together, and at the autoscaler maximum.
- Separate pool checkout wait from query time. A long wait beside fast queries means connections are held too long, not that the pool is too small.
- Hunt connections held across an HTTP or model call, `idle in transaction` sessions, and nested checkouts, where every holder waits for a second connection.
- Transaction-mode poolers drop session state: check session advisory locks, `SET`, `LISTEN`, and prepared statements.
- **Probe:** compute `peak` from deployed configuration, then compare it with `pg_stat_activity` grouped by application and state under load.

## 4. Hot-table DDL

- Set a short `lock_timeout` and retry with backoff. A DDL statement merely **waiting** for `ACCESS EXCLUSIVE` queues every later reader and writer behind it. Bound ordinary DDL with `statement_timeout` too.
- Build indexes with `CREATE INDEX CONCURRENTLY`, outside a transaction, in a session whose `statement_timeout` allows the full build. A failed build leaves an invalid index that still costs writes, and `IF NOT EXISTS` then skips over it. Verify, and on failure drop it concurrently and rebuild:

  ```sql
  SELECT indisvalid, indisready FROM pg_index WHERE indexrelid = 'schema.index_name'::regclass;
  ```

- Add constraints as `NOT VALID`, then `VALIDATE CONSTRAINT` separately. Check whether a type change or volatile default rewrites the table. Backfill in small committed batches.
- **Zero write amplification without a reader:** every new column or index names the query that reads it. Indexing a frequently updated column also defeats heap-only updates. Check `pg_stat_user_indexes.idx_scan` on the primary **and** replicas before calling an index unused.
- **Probe:** hold a long read transaction on a disposable copy, run the migration, and prove concurrent reads and writes continue.

## 5. Reverse-proxy health checks and idle sockets

- **Active** checks poll a health path in the background. **Passive** checks count failures of real requests, so users pay for detection. Confirm which one is actually on: in Caddy, passive checking is off until `fail_duration > 0`, and `max_fails` defaults to `1`.
- `max_fails 1` with one upstream turns a single transient failure into a full outage for `fail_duration`. Size both against the upstream count and restart time.
- Dynamic DNS upstreams can skip background probes silently. Caddy runs no active checks on them, so a configured `health_uri` proves nothing there.
- **Idle-close race:** if the upstream's `keepAliveTimeout` is shorter than the proxy's idle keepalive, the proxy can reuse a socket the upstream is closing and return `502` with `EOF` or a reset. Keep the proxy's idle timeout **below** the upstream's, and set both explicitly: Node before v27 closes idle sockets after about `5s`, while Caddy keeps them for `2m`.
- Retries hide this race for idempotent requests only, so `502`s that cluster on `POST` after quiet periods are the signature. Passive checks can then eject the healthy upstream.
- **Probe:** send requests over one connection after idle gaps just under, at, and just over the upstream timeout. Then kill one upstream and measure failed requests until ejection and time until recovery.

## 6. Query, scan, and cache growth

- **N+1:** count queries per request at 10 and 100 rows. The count must stay constant. Check serializers, lazy relations, and per-item permission checks.
- **Unbounded work:** every list has a server-enforced limit, and deep pages use keyset pagination rather than `OFFSET`. Run `EXPLAIN (ANALYZE, BUFFERS)` at production-like size and compare rows read with rows returned. `ANALYZE` executes the statement, so wrap writes in a rolled-back transaction.
- **Cache-key cardinality:** multiply the distinct values of every key component. Raw URLs, timestamps, and user ids push the hit rate toward zero. A missing tenant, locale, or permission component is worse: it serves one user's data to another.
- Bound entry count and size, coalesce concurrent misses, and jitter expiry. Metric labels follow the same cardinality math.
- **Probe:** replay a realistic key distribution, then report hit rate, evictions, and origin load when one hot key expires.

## 7. Report

| Lane | Status | Baseline `p50/p95/p99` (n) | Mechanism at `file:line` | Smallest fix | Predicted -> measured |
| --- | --- | --- | --- | --- | --- |

Rank by user-visible time or outage risk removed, not by code smell. Close with refuted hypotheses, the exact workload and data size, and the lanes not measured.
