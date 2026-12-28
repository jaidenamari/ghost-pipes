---
name: security-audit
description: "Refutation-first security audit of trust boundaries, privilege escalation, fail-closed defaults, filesystem and service teardown races, SSRF egress, and secret hygiene, where every finding carries a reproduction or is dropped."
---

# Security Audit

An audit is a list of attacks that were tried, not a list of patterns that looked risky. Trace attacker-controlled bytes to an authority decision or a dangerous sink, then try to kill each candidate before reporting it.

## 1. Refutation protocol

1. **Map before reading for bugs:** entry point -> principal -> authority check -> sink. Include the side doors: batch and export routes, websockets, webhooks, queue consumers, admin CLIs, cron jobs, and preview deployments.
2. **State each candidate as an attack:** attacker position, exact input, missing check at `file:line`, and the asset gained. No concrete gain means no finding.
3. **Refute it:** look for an upstream guard, an unreachable path, or an attacker who already holds the same privilege. Record what killed it.
4. **Reproduce survivors** against a disposable instance with synthetic credentials: hostile request -> observed effect, beside the legitimate request that must keep working. Never probe production or third parties without written authorization.
5. **Label honestly:** `proven` (reproduced), `unproven` (traced, not run), or `refuted`. Never raise severity to compensate for missing evidence.

## 2. Trust boundaries: verified claims, not client assertions

- Identity, tenant, and role come only from a server-side session or a token whose signature, pinned algorithm, `iss`, `aud`, and `exp` were verified. Decoding a token is not verifying it.
- `X-User-Id`, `X-Forwarded-*`, `Host`, URL and body ids, and `Origin` from non-browser clients are attacker input. Proxy-injected identity headers count only when the proxy strips inbound copies **and** the origin is unreachable except through that proxy.
- Every object lookup filters by the tenant in the verified claim, not the tenant in the path.
- Webhooks verify a constant-time signature over the raw body and enforce a replay window.
- **Probe:** keep one valid token and swap the id in the header, path, query, and body in turn. Each attempt must be denied with zero side effects.

## 3. Escalation through ungated parameters, features, and scopes

- List every request field that widens authority or spend: `role`, `scope`, `plan`, `owner_id`, `limit`, `model`, `debug`, `callback_url`, feature flags. Each needs a server-side gate; hiding a control in the UI is not one.
- Reject unknown fields at the boundary, so mass assignment cannot reach a privileged column.
- Token refresh, exchange, and delegation return a subset of the granted scope, never the requested scope.
- Sibling paths to one action share one gate. Cached authorization is keyed by principal and scope, and dies on revocation.
- **Probe:** send each privileged field from the lowest role, on create **and** update, then read the stored state back.

## 4. Fail closed

- An unset secret, empty allowlist, unreachable key set, policy timeout, or parse error must deny. Hunt `if (secret) verify(...)`, `catch { next() }`, `default: allow`, HMAC with an empty key, `undefined === undefined`, and guards written as `assert` that vanish in optimized builds.
- Validate required security configuration at boot and refuse to start without it.
- **Probe:** unset each auth variable one at a time, then make each auth dependency time out. Expect a refused boot or `401`/`403`/`503`, never `200`.

## 5. Filesystem and service teardown

- **Symlink and parent rename:** check-then-open on a path is a race. `O_NOFOLLOW` protects only the final component; a renamed or swapped parent still redirects the open. Hold a directory fd and use `openat`, or `openat2` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS`, create with `O_CREAT | O_EXCL`, and `fstat` the opened fd rather than the path.
- **Open inodes:** unlinking revokes nothing for a process that already holds the fd. `shred -u` overwrites the shared inode in place, so running it before teardown feeds garbage to a live service, which may crash or write the secret back from memory. Order: stop the service and every unit that can restart it -> prove zero holders (`fuser`, `lsof`, and `lsof +L1` for already-unlinked files) -> shred -> rotate the credential.
- `shred` guarantees nothing on copy-on-write, journaled-data, snapshotted, or flash storage. Rotation is the revocation; erasure is only cleanup.
- **Socket activation:** stopping `ssh.service` leaves `ssh.socket` listening, and the next connection starts the service again. Stop or reconfigure both. A changed `Port` or `ListenAddress` takes effect only after `systemctl daemon-reload` and `systemctl restart ssh.socket`; a socket drop-in needs an empty `ListenStream=` first, or it adds a listener instead of replacing one.
- **Probe:** `systemctl list-sockets` and `ss -tlnp` after the change, then connect from a network that must be refused. Keep a second session open throughout.

## 6. SSRF and egress isolation

- Any server-side fetch of an influenced URL counts: webhooks, importers, image proxies, link previews, PDF and headless-browser renderers.
- Allowlist schemes and, where possible, hosts. Resolve once, reject the address if it is not public, and connect to that same address so DNS rebinding cannot swap it. Repeat on every redirect, and drop credentials across origins.
- Reject loopback, `0.0.0.0/8`, RFC1918, `100.64.0.0/10`, link-local `169.254.0.0/16` (instance metadata at `169.254.169.254`), `fc00::/7`, `fe80::/10`, and IPv4-mapped IPv6 forms of all of them.
- Application checks are one layer. Also deny private ranges and metadata at the workload's network egress; on AWS, require IMDSv2 with a hop limit that containers cannot cross.
- **Probe:** a public URL redirecting to the metadata address, an integer-encoded IPv4, a hostname with a private `AAAA`, and a rebinding hostname. Prove denial from inside the workload's own network namespace.

## 7. Secrets, file modes, and git leaks

- Secret files are `0600` in `0700` directories **from creation** (`umask 077` or an open mode). A later `chmod` leaves a readable window.
- Keep secrets out of argv, URLs, logs, error reports, image layers, build args, and client bundles. Inspect the built artifact, not only the source.
- Scan all history, not just the tip: a secret scanner over every ref, plus `git ls-files` for tracked `.env`, key, and database files.
- A leaked secret is rotated first; history rewriting comes second and never replaces rotation. Report location and type, **never the value**.

## 8. Report

| Severity | Status | Attacker -> asset | `file:line` | Reproduction | Smallest fix | Regression check |
| --- | --- | --- | --- | --- | --- | --- |

Rank by reachable impact, not by category. Close with refuted candidates and what killed them, then the surfaces not examined. "No findings" without that coverage list is not a result.
