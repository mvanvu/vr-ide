# Review FX-R (b11d89f on a68c8b2) — opus, saved by the leader (reviewer has no write tool)
APPROVED, 1 minor.
- [minor] tests/remote_guard.rs:1875-1876 (self-test :3077-3101): guarded step WITH the second place's tab open is not pinned; a later simplification to `guard_other && !other_tab` would pass silently. Fix: third step in remote_guard_unguarded_step_reports_the_other_mark_without_its_tab with mixed_window(Active::Ssh), open the other place's file, assert the alarm; rename to ..._other_mark_by_guard_and_tab.
## Written positions
- (a) vr-server-procs in SERVER_THREADS: agreed — exact comm, only from vr-server procs.rs:167 (testkit dev-dep only), local children still tracked.
- (b) D216 home_ssh: AGREED in writing — Home only, cwd == home exactly, ssh only; both sides self-tested; F5 class still caught by the Plain slash sweep; no new blind spot.
- (c) spawn_cwd: confirmed, minor above. (d) lifecycle 3a bounded wait same assert; 3b matches plan ssh-ws §2 Drop/Restore + S11 reconnect, stricter.
## Rule check FX-R: oracle (a)(b)(c)(d) pass · BASE-51 pass · no product files pass
