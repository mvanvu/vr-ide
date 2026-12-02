# Review P4-4 (docs) - CHANGES

Checked README.md and docs/team.md (HEAD 22225fd) against master code. No text names vr-team.
All listed claims hold (defaults repo/branch, 20 s wait, 5 min, fast-forward only, 256 MiB / symlink /
submodule refusals, runs/<id> pins, no-team before first clone, SSH, per-session enabledPlugins false,
migration only for Then::New team, git-config isolation, failed-first-clone throttle) except:

1. docs/team.md "Offline" first sentence ("A missing network never blocks a session that already has a
   snapshot") and "Changing team.plugin_repo or team.plugin_branch ..." bullet. Code: plugin_src.rs:418 and
   :543, wait_first treats PluginError::OtherSource (clone differs from settings) like NoSource: the old
   snapshot is not handed out, the session waits up to 20 s for the new clone and, if it fails, starts
   without the plugin; a team start fails with "not started: ai-dev-team is not available". Docs say old
   snapshots "stay" but omit that until the new source is cloned no session gets one. Same for a damaged
   clone (PluginError::Damaged at plugin_src.rs:156, no snapshot, NoPlugin notice until re-download).
   Fix: qualify the Offline sentence and add that after a settings change sessions get no plugin until
   the first clone of the new source succeeds.
2. docs/team.md Getting the plugin, "A session that needs it ... waits up to 20 seconds" and Offline "a
   session started in between does not wait": wait_first (plugin_src.rs:426-433) also waits up to 20 s
   when a clone is still running (a slow first attempt), not only when none exists; "does not wait" holds
   only after the attempt has ended. Minor: say "does not start another wait once the attempt failed".
3. docs/team.md pins: "A session start also starts a fetch when one is due" is not true for a pinned
   team restart/switch/reopen (Need::Pinned uses snapshot_for, team_start.rs:570, which does not kick a
   fetch). Minor wording: "an ordinary session start".

Otherwise accurate. Re-review after 1 (needed) is enough.

## Round 2 (HEAD 4fe776e) - CHANGES (one sentence)

Findings 1-3 of round 1 are fixed, except that finding 1's "damaged clone" remark in my own review was
wrong and the developer copied it. Code, not the review, decides:
- `PluginError::Damaged` is built in one place only, plugin_src.rs:1450, when a snapshot being
  written fresh has a file whose hash differs from its ls-tree oid. `repo_with`/`reader()`
  (plugin_src.rs:581-) never returns it, so `snapshot_now`/`wait_first` do not treat it like NoSource.
- An existing snapshot is judged by its own files against the ls-tree oids, "never by the clone's blob
  bytes: a damaged clone cannot move a good snapshot aside" (plugin_src.rs:988-990). The branch only
  moves after its snapshot was exported and verified, so the current commit's good snapshot is still
  handed out while the clone is damaged. The flag only makes the next due download clone afresh
  (plugin_src.rs:715-745, :979-982). P4-1 round-2 notes are right.
- A session gets no snapshot from damage only when a snapshot must be written from the damaged
  clone (e.g. a pinned commit whose snapshot was removed): then a NoPlugin notice / "not started".
So docs/team.md 4fe776e is wrong in two places: "A damaged clone behaves the same until it is
downloaded again." (Getting the plugin, settings bullet) and "or a damaged clone, is the exception" in
the Offline intro.

Exact fix: delete the sentence "A damaged clone behaves the same until it is downloaded again." and
change the Offline intro to "A missing network never blocks a session while the clone matches the
settings (a changed `team.plugin_repo` or `team.plugin_branch` is the exception: see [Getting the
plugin](#getting-the-plugin)):". Optionally add to Getting the plugin: "A clone with damaged objects
is downloaded again at the next due fetch; sessions keep the verified snapshot they have meanwhile,
and a snapshot that would have to be rewritten from the damaged clone is not handed out."
Everything else in 4fe776e (fetch wording for pinned tabs, 20 s wait while a clone runs) matches the code.

## Round 3 (b7c85aa) - APPROVED

The commit matches plugin_src.rs: Damaged is raised only at :1450 for a freshly written snapshot; an
existing snapshot is checked against ls-tree oids, not the clone's bytes (:988-990), so it is still
handed out; the flag only brings a fresh clone at the next due download (:715-745, :979-982). The
Offline intro no longer lists a damaged clone; the OtherSource exception stays correct (:418, :543).
docs/team.md:117 ("a damaged or changed snapshot is moved aside and exported again") is about the
snapshot, not the clone, and is right. No other change needed.
