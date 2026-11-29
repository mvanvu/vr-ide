# E1 cross toolchain (env)

## Installed (user-level, no sudo, no rc/system changes)
- rustup targets: x86_64-unknown-linux-musl, aarch64-unknown-linux-musl (toolchain rustc/cargo 1.100.0) under ~/.rustup
- cargo-zigbuild 0.24.1 (`cargo install --locked`) -> ~/.cargo/bin/cargo-zigbuild
- zig 0.17.1 (official x86_64-linux tarball) -> ~/.local/share/zig/0.17.1, symlink ~/.local/bin/zig
  - cargo-zigbuild README documents no supported zig version; chose latest stable.
  - sha256 3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a matched ziglang.org/download/index.json (minisign not installed, so signature not checked; .minisig downloaded only).
- PATH line needed: PATH=$HOME/.cargo/bin:$HOME/.local/bin:$PATH

## Verification
- Scratch crate qa-artifacts/E1/hello (outside repo): `cargo zigbuild --release --target <t>`
  - x86_64-unknown-linux-musl: ELF 64-bit LSB executable, x86-64, statically linked, stripped (runs, prints "hi")
  - aarch64-unknown-linux-musl: ELF 64-bit LSB executable, ARM aarch64, statically linked, stripped
- `cargo zigbuild -p vr-term --target x86_64-unknown-linux-musl --target-dir $TEAM_WS/qa-artifacts/E1/target` from repo: exit 0, "Finished dev profile in 14.25s"; portable-pty 0.9.0 and alacritty_terminal 0.26.0 compile on musl. Log: qa-artifacts/E1/vrterm.log. Not run: aarch64 for vr-term, tests.
- Repo untouched by me (git status differs only by .ai-dev-team/user-rules.md, not mine).
- Note: `cargo zigbuild --version` is unsupported; use `cargo-zigbuild --help` / install log.

## local.md tools: line
tools: cross-musl: PATH=$HOME/.cargo/bin:$HOME/.local/bin:$PATH; `cargo zigbuild --release --target {x86_64,aarch64}-unknown-linux-musl` (cargo-zigbuild 0.24.1, zig 0.17.1 at ~/.local/share/zig/0.17.1, user-level)

Nothing left running.
