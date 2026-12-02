# Review P2-14: team-wide account switch

Reviewer: dev-team reviewer (read-only, code + security). Branch team/p2-14 (317a730, master eedc737 merged), `git diff master...HEAD`: orch/accounts.rs, ai/switch.rs, ai/limits.rs.

## Verdict

**APPROVE with follow-ups**: 0 Critical, 0 High, 2 Medium, 3 Low, 2 Info. Nothing blocks the merge: the module is not wired yet (P2-14b), and both Mediums are cheap to fix here or fold into P2-14b. Fix F1 before P2-14b goes live.

Tests: TESTS_PLACEHOLDER

## Checked and OK

- **No account held twice.** `holds: BTreeMap<String, AccountLock>`, and `take()` returns `None` for a name that is already held. `holds.entry(name).or_insert(lock)` handles the rest. A hold taken in `take()` and then failing `acc::ready` is dropped on the spot. `release()` keeps only the current account plus the accounts of live runs started here. A run that did not stop keeps its account's hold, because it is still live and still mapped. Holds are flock *shared* locks (`acc::hold`), the same as for ordinary sessions, so they never block the leader or a tab on the same account. The tests assert `held()` together with `free()` (exclusive-lock probe).
- **Races between two limit events.** `handle_limit` and `tick` take `&mut self` and run on one consumer thread, so events are serialized. The event's handle is retired before anything else happens, so a late event from a run the switch ended returns `Ignored`. The test covers this (T2 late, T4 joining b with no second hold). The worker side refuses a second run of one session (WorkerEnv F6), which backs this up.
- **Every worker paused before any resume.** In `move_workers`, the pause loop finishes before the resume loop starts, and a run whose `pause` returns false is never resumed. In the wait path, workers that did not stop are paused again by the later `tick`, and are resumed only if they have stopped by then. The target is chosen and held (`choose`/`take`) before any worker is touched.
- **Resume by stored session id only.** `Team::resume` takes `Live.session`. The e2e test checks `--resume <stored id>`, no `--session-id`, and stdin = RESUME_PROMPT only, with no brief text.
- **History link of the target (SEC-28).** `take()` calls `history::ensure` before the hold, in the same order as `switch::take`/`share_history`, because migration needs the exclusive hold. A broken link refuses the account and leaves it as it is (tested). With `shared_history: None`, no named account can be a target.
- **Account names.** `choose` gets them only from `acc::for_tool` and re-checks each candidate against that list. An event names a run, never an account.
- **All accounts limited.** The workers wait until `earliest_reset` (own reset included) + RESET_MARGIN. With no known reset they retry after GUESSED_LIMIT. Scheduling stays paused throughout. Tested.
- **Leader tab.** The module has no `App` access. The shared state and the shared holds are what ordinary sessions use too.
- **USER-7 refactor preserves behaviour.** `next_account` = first of `candidates(...).0`. `candidates` walks `order_after(current, all)`, drops `tried` and splits on `known_usable`, which is exactly the old filter/find. No other caller changed. `Skip::text` only became pub.
- **limits.rs.** `message_limit` is new and calls the same `Tool::limit` on the trimmed text. `limit_hit`/`limit_hit_at` are untouched. `record_limit`/`record_guess` only became pub, with no body change.
- Rider review_P2-9: `a_failed_switch_of_a_team_tab_revokes_the_old_token` asserts the failure notice, that `bind_root(old)` is refused (revoked), that no hold is left, and that b is exclusively holdable.
- Merge check: `git merge-tree --write-tree master HEAD` is clean (master is the merge base).

## Findings

1. **Medium: the source conversation's history is never checked as shared, so a cross-account resume can lose the conversation.** `orch/accounts.rs:150` (`new`), `:200` (`spawn_env`), `:513` (`take(None)`).
   - The ordinary switch carries the id along only when `s.shared` is true, meaning the history of the account being left was linked at start (`switch.rs` `to_account`: `.filter(|_| s.shared ...)` and `id.filter(|_| shared)`).
   - The team switch has no such check. `new()` holds the initial account without running `history::ensure`. `spawn_env()` starts workers on it without the link check. So a worker on an account whose `projects` entry is a private folder writes its transcript there, and `--resume <id>` on the target cannot find it. The run then fails, or claude starts without the task context. The e2e fixture itself spawns on account a without a link.
   - `take(None)` also accepts claude's own config when `cfg.shared_history` is `None`. In that case the default config's history is not known to be the one the source used.
   - Fix:
     - Run the same `take()` checks (`history::ensure` with a refusal when not shared) on the initial account in `new()`, or refuse `new()` / return an error from `spawn_env()` while the current account's history is not shared.
     - Record per run whether it started shared. At switch time, keep an unshared source run paused with a notice instead of resuming it elsewhere.
     - Make `take(None)` require `cfg.shared_history.is_some()`.
     - Add a test: initial account with a broken link → refused or not resumed.
2. **Medium: the `spawn_env()` / `started()` pair has a TOCTOU that misattributes a run's account.** `orch/accounts.rs:200-208`.
   - The scheduler reads the lock-free `pause_flag`, builds the env from `spawn_env()` (account a), and spawns. Meanwhile a `handle_limit` switches `current` to b. Then `started(handle)` records the run on **b**, while it really runs on a.
   - Consequences:
     - That run is not paused with the other a-workers.
     - Its later limit event is recorded against b.
     - `release()` can drop a's hold while a process still runs on a, which breaks SEC-O10's "hold per account in use".
   - Fix: make the API atomic. Have `spawn_env()` return the account it was built for (e.g. `(Option<String>, Vec<..>)`) and take that account in `started(handle, account)`. Or document and enforce that P2-14b holds one mutex across `scheduling_paused` → `spawn_env` → spawn → `started`, and refuses the spawn when `current` changed in between. Add a test.
3. **Low: `account_of` falls back to `current` for an unknown handle, and `runs` is bounded by insertion order.** `orch/accounts.rs:53`, `:232`.
   - A long-lived run can be evicted from `runs` by 256 newer starts. Any run the runtime forgot to report via `started()` is also unknown.
   - Either way the run is then attributed to the current account. This gives the wrong `from`, it skips pausing the right group, and `release()` can drop a hold that is still in use.
   - Fix: prune `runs` against `team.live()` (for example in `release()`) instead of by count, and treat an unknown handle as "account unknown". That is: pause that run only, notice it, and do not resolve it to `current`.
4. **Low: workers left in `kept` are dropped from all tracking.** `orch/accounts.rs:336`, `:345`, `:377`.
   - These are cap reached, resume failed, and on the env-failure path. They stay paused, but nothing retries them, and nothing surfaces them except a notice string. Scheduling resumes (`:383`) with those tasks still marked in progress on the board.
   - Fix: return enough data for P2-14b to put the row back (e.g. `kept: Vec<(task_id, reason)>`), or keep them in a parked list that `tick` retries after the window. At minimum, state the runtime's duty in the `Outcome::Switched` docs.
5. **Low: a merged wait loses the earlier `from`.** `orch/accounts.rs` `move_workers` Err branch → `wait_for(skipped, all, from, now)`. When a second event (from another account) arrives during a wait, the new `Wait.from` replaces the old one. `tick(again=true)` then re-considers only the newer account first. Harmless today, because both stay limited and the candidates still cover the old one, but it is easy to get wrong later. Fix: keep `from` per worker, or comment the intent.
6. **Info: `limits::message_limit` has no production caller yet.** It is used only by its test. The stream's `LimitSignal` comes from `orch::stream`. Either wire it where P2-14b needs it, or drop the export so no second, divergent matcher exists.
7. **Info: the wait notice shows the reset without RESET_MARGIN.** It says "the workers go on at {when}", but `tick` waits `until + RESET_MARGIN`. This is cosmetic. Either add the margin to `when` or word it "after".
