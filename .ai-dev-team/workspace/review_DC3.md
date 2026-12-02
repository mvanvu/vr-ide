# Review DC3 — cleanup category layer + docker category

Branch team/dc3 @ e9c5f6e, diff `master...team/dc3`. Static review only; nothing run against a real docker.

**Verdict: CHANGES_REQUESTED** (1 major, 6 minor)

## Findings

### [major / security medium] cat/docker.rs:83-89, 341 — build-cache commands go to buildx's current builder, whose endpoint is never checked (SEC-C7, M5)
Data path: `docker builder du|prune` → docker CLI ≥ 23 with the buildx plugin installed forwards `builder` to `docker buildx` (the plan's own machine fact "`builder du` < 1 s" shows forwarding is active here: the classic CLI has no `builder du`). buildx acts on its *current builder* (`~/.docker/buildx/current`, set by `docker buildx use`), not on the endpoint `ready()` checked.
Scenario: user has `docker buildx create --driver remote tcp://ci-box:1234 --use` (or a builder on an ssh context, or a `docker-container`/kubernetes builder). The local context is `unix://` so the check passes; the scan lists the remote builder's cache as "docker build cache", preselected; on confirm `docker builder prune --force --filter until=168h` prunes a shared remote builder. With an inactive `docker-container` builder, `du`/`prune` boot it and may pull `moby/buildkit` (a download, which M5 says must hide the category).
Fix: pin the builder to the checked daemon: set `BUILDX_BUILDER=<context name>` (the docker-driver builder of a context is named after it; `default` when DOCKER_HOST is used) in the env of both builder commands, the name read with the same probe (`docker context inspect --format '{{.Name}} {{.Endpoints.docker.Host}}'`); add a fake-docker test asserting the env on `builder du` and `builder prune`. Verify once on a real docker with a non-default buildx builder (QC).

### [minor] cat/docker.rs:250-280, 506 — endpoint checked, then the child resolves it again
Scenario: the user runs `docker context use remote` between `ready()` and `act()` (or the CLI reads a different `currentContext`); the action goes to the new endpoint. Tiny window, user-made.
Fix: pass the checked host to every docker child as `DOCKER_HOST=<checked unix:// host>` (overrides any context), so the check and the action use the same value.

### [minor] cat/docker.rs:91, 398-418 — an image tagged in two repositories can never be removed
Scenario: `myapp:v1` + `registry.example.com/myapp:v1` (normal after `docker tag` for a push) → one row; `docker image rm <id>` without `-f` fails "referenced in multiple repositories". Visible `Failed`, no data loss, but the row is offered as removable. (The test fixture uses two tags of one repo, which real docker does remove.)
Fix: remove by reference (`docker image rm <repo:tag>` per tag, each validated by a reference regex, no leading `-`), or block such rows with that reason.

### [minor] cat/mod.rs:438-439 — output reader joined without a deadline
Scenario: a grandchild that left the child's process group (e.g. a docker CLI plugin, if the CLI starts it with its own pgid — uncertain) keeps the pipe open after TERM/KILL; `rd.join()` waits past the box.
Fix: read with a deadline (non-blocking pipe + poll, or join with a timeout and abandon the reader thread after `TERM_GRACE`).

### [minor] cat/docker.rs:218, 230, 324 — raw tool text in `Row::Unavailable`
`bad size {s}`, `bad CreatedAt {c}` embed daemon output unsanitized; the log escapes it, but DC6 may show the reason. Fix: wrap with `display()`.

### [minor] cat/docker.rs:359 — `ps --size` timeout hides the whole stopped category (D161)
`--size` walks every container's upper layer; with many large containers the 10 s probe times out and `docker_stopped` disappears. Fix: on timeout, list without `--size` (size unknown), within the scan box.

### [minor] cat/docker.rs:179-194 — date parse bounds
No bound on year or seconds; an absurd year overflows `days * 86_400` (panic in debug). Fix: year 1970..=9999, seconds ≤ 60.

## Judged without finding
- No path removes volumes, a running container or a tagged image unconfirmed: `clean` rebuilds argv from `(category, key, docker_age_days)`, requires equality with the stored argv, re-checks mode/off and `argv_safe`; ids hex-validated; no `-f`/`-v`/`-a`/`volume`/`system`; docker itself refuses running containers and in-use images. Scan runs only read-only probes (test asserts).
- Non-local endpoint: `DOCKER_HOST` precedence matches the CLI (DOCKER_HOST > DOCKER_CONTEXT > config); `tcp://`, `ssh://`, `fd://`, relative unix paths refused; root-only socket hides docker. Residual: a `unix://` socket forwarded from another host (ssh -L) cannot be told apart — acceptable.
- sudo/doas/pkexec/su/run0: refused by name, through symlinks (canonical name), as set-id file, and as any argv word. A wrapper script calling sudo is outside reach (stdin /dev/null, no tty).
- ToolEnv: allowlist + fixed vars; LD_PRELOAD, GIT_*, wrappers dropped; PATH absolute entries only.
- D161: no network category — agree (no disk, not in plan/settings); preselection = mode — matches D128/D129; freed size not measured, exit logged — acceptable. `--size` — see minor above.
- Registry equals `CLEANUP_CATEGORIES` (test). Tests: PATH = temp bin + symlinked utilities, `ToolEnv::from_vars` only, socket is a temp listener; real docker unreachable.

## Rule check DC3
| Rule | Status | Evidence |
|---|---|---|
| AC-C1' (docker) | pass | dangling → `image prune --force --filter until=…` only after `clean`; confirmed_items_… test |
| AC-C3 | pass | ask rows listed with size, unchecked; off not listed nor probed |
| D128 | pass | defaults auto for dangling/build cache, ask for stopped/tagged; age from setting |
| D129 | pass | no unattended path; preselection only |
| USER-4 exc. 3 | pass | own prune/rm commands, no volumes, no sudo (red proofs in notes) |
| USER-13 | pass | availability, argv, refusals decided in code |
| D125 | pass | config.json never read; tests use temp HOME/PATH |
| SEC-C1 | pass | see "judged" |
| SEC-C2 | pass | resolve/check_argv + tests |
| SEC-C3 | pass | argv only, id regex, strict JSON/Reclaimable, 1 MiB cap, cwd state dir |
| SEC-C7 | **fail** | buildx builder endpoint unchecked (major above) |

## Files read
- crates/vr-ide/src/cleanup/cat/mod.rs — read
- crates/vr-ide/src/cleanup/cat/docker.rs — read
- crates/vr-ide/src/cleanup/cat/projects.rs — read
- crates/vr-ide/src/cleanup/cat/tools.rs — read
- crates/vr-ide/src/cleanup/mod.rs — read (diff; `child_wall`)
- crates/vr-ide/src/place_audit_tests.rs — read
- followed: cleanup/prio.rs (`command`, `run`), orch/watchdog.rs (`terminate` = group signal), ui/safe_text.rs (`sanitize`), cleanup/log.rs (`line` escapes)

---

# Round 2 — fix round 1 (77045e4, diff e9c5f6e..HEAD)

**Verdict: APPROVED** (round 1 findings closed; 2 new minors, non-blocking)

## Round 1 findings
| Finding | Status | Evidence |
|---|---|---|
| major: buildx builder unchecked | closed | `ready` reads `{{.Name}} {{.Endpoints.docker.Host}}` (name validated); every later child gets `DOCKER_HOST=<checked>`, `BUILDX_BUILDER=<context>` (`default` under DOCKER_HOST), `DOCKER_CONTEXT` dropped (`ToolEnv::pin`, pinned values appended last so they win); `buildx inspect` gate in scan before `du` and again in `clean` before `prune`; tests every_command_is_pinned…, a_remote_or_stopped_builder… (incl. builder swapped between scan and confirm → Refused, nothing run); red proof logged |
| minor: endpoint re-resolved | closed | same pin; pinned_values_replace_the_users… |
| minor: multi-repo image | closed | row blocked with `MULTI_REPO`, argv empty, unchecked; digest-only refs in another repo also count (conservative) |
| minor: reader join unbounded | closed | channel + `recv_timeout` ≤ min(child wall end, now + TERM_GRACE); probe with an open pipe → hidden; linger test with a `setsid` grandchild |
| minor: raw text in reasons | closed | `display()` on size/CreatedAt/context/buildx text; test |
| minor: `ps --size` timeout | closed | `ProbeErr::TimedOut` → re-list without `--size`, bytes 0, label note; a boxed cut stays `Cut` |
| minor: date bounds | closed | year 1970..=9999, seconds ≤ 60 |
| QC D1 sum overflow | closed | saturating fold; `parse_size` > 1 EiB → None |

## Adversarial notes on the new gate and pinning (no finding)
- `BUILDX_BUILDER=<context>` can name a stored buildx instance created before a same-named context (buildx looks up stored instances first). The gate still holds: `remote`/`kubernetes` drivers are refused and a `docker-container` node must report the context name or the checked host as its endpoint and be `running`.
- Unknown `buildx inspect` layouts (e.g. a future `Devices:` section with `Name:` lines) open a phantom node with no endpoint → build cache hidden. This fails closed.
- No buildx → build cache hidden. The classic CLI has no `builder du`, so nothing is lost.
- A context switch between scan and confirm sends the confirmed command to the newly checked local daemon. It is still local and still confirmed; ids from the old daemon simply fail. Acceptable.
- Tests never reach a real docker: the only `/usr/bin/docker` and `/run/docker.sock` strings are inputs to pure checks (`check_argv`, `argv_safe`, `parse_context`, `child_vars`). Nothing is executed or connected.

## New findings
### [minor] cat/mod.rs:476-480: the reader deadline can drop the output of a probe that ends near its wall
Scenario: a probe exits normally a few ms before `now + wall`. `until` is then about now, so `recv_timeout` may expire before the reader has seen EOF. `open = true` and the category is hidden with "output stayed open" for this scan; Rescan recovers.
Fix: after a normal `Exited`, wait `TERM_GRACE` from the exit (`Instant::now() + TERM_GRACE`), still capped by the pass deadline rather than the child's wall.

### [minor] cat/docker.rs:2395-2402: the adopted time-box test no longer proves the box
The box is 4 s, so the waiter should end the child by ~4 s and the shim backstop would only get there by ~5 s. The test still accepts 15 s and `Failed(_)`, so it can tell neither a waiter that never terminates (shim backstop) nor a child that overstays by several seconds from the correct behaviour. The 10 s reap poll and the 20 s bound on the 5000-row scan are fine: they are upper bounds on early-exiting loops and no-hang guards.
Fix: assert `Outcome::NoTime` only (the waiter ended it inside the box). Compare `took` with `box + TERM_GRACE + margin` (e.g. 9 s) or, better, with the product seam: `ChildEnd::Ended`, not ended by the shim. Leave the load margin in the reap poll only.

## Rule check DC3 (round 2)
| Rule | Status | Evidence |
|---|---|---|
| AC-C1' (docker) | pass | unchanged; prune only after `clean` |
| AC-C3 | pass | ask rows listed with size, unchecked; preselection_follows_mode_for_all_81_combinations |
| D128 / D129 | pass | unchanged |
| USER-4 exc. 3 | pass | user4_nothing_outside_dockers_own_commands_is_touched (verbs incl. `buildx`, `-a` only in `ps -a`) |
| USER-13 | pass | builder/endpoint decisions in code |
| D125 | pass | config.json never read; temp HOME/PATH |
| SEC-C1 / C2 / C3 | pass | tampered/privilege/hostile-output tests |
| SEC-C7 | pass | pin + buildx gate (was fail) |

## Files read (round 2)
- crates/vr-ide/src/cleanup/cat/mod.rs: read (diff)
- crates/vr-ide/src/cleanup/cat/docker.rs: read (diff; new and adopted tests)
