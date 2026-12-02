# review S4b: APPROVED

Files read: crates/vr-ide/src/place_jobs.rs (read), crates/vr-ide/src/remote_file_tests.rs (read).
No findings. grep for `|| true` / `&& false` in the commit: empty.

- Save As cases: `finish_save` sets `views[i].place` to `place_of(app,i)`, which is the same `doc_place` that routed the job (place_jobs.rs:723). Bytes and view place cannot diverge.
  - local to local: place stays local, no change.
  - server to server: place already the server's, no change.
  - LOCAL window with places: the place is the tab's own place and the job never crosses places, so the view keeps it.
  - LOCAL untitled tab in the old remote window: place becomes the window's place, which is the fix.
  - Stale place: none. The doc path is set at place_jobs.rs:839 and the view place at :844, with no gap. If the tab closed meanwhile, `doc_ref.find` returns early.
- Test: red.txt fails at the remote-content assertion (the plain Save went to the wrong place). green.txt passes. The no-local-write check `snapshot(&fx.local) == before` runs after that assertion, so red never reaches it. It still holds in green and the decoy `n.txt` is in the snapshot, so it is real.
- B5: the change is only reachable when `doc_place` hits the remote-window branch (`is_remote()` is false on master), so it is neutral.
- USER-13: the place is decided in code, not by the model or the user.
