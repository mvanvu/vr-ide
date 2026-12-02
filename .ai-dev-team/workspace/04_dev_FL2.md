# FL2: fast CLOEXEC sweep in pty spawn

- Change: crates/vr-server/src/pty.rs. The pre_exec now calls `cloexec_from_3(nofile, true)`.
  It lists /proc/self/fd with rustix RawDir on a 2 KiB stack buffer (no allocation) and sets
  CLOEXEC on each fd >= 3. Falls back to the old bounded per-fd walk when /proc cannot be opened/read.
- close_range was NOT used: rustix 1.1.6 does not expose it, and tests/conn.rs
  (conn_helper_source_opens_no_socket_or_fifo) bans `libc::` and `syscall(` in vr-server/src.
- Other walks: none (grep FD_WALK_MAX only in pty.rs).
- Tests (pty::tests): cloexec_range_stops_fd_inheritance (/proc path) and
  cloexec_walk_fallback_stops_fd_inheritance (seam `use_proc=false`): a non-CLOEXEC fd 10+ is not inherited.
- Results: vr-server tests pass (fs_write_exit_without_a_save_does_not_wait failed once under load
  from other heavy jobs, passes alone); vr-ide --lib remote_ai_ 15 passed; fmt and clippy -D warnings OK.
