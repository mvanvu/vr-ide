# MRGC
Resolved the conflict in crates/vr-ide/src/ui/mod.rs: picker_rect then explorer_surface, both before the test module, each closed with its own brace; markers removed; explorer_surface appears once. rustfmt applied. clippy -p vr-ide --all-targets -D warnings: exit 0. File left unstaged.
## Files
- crates/vr-ide/src/ui/mod.rs
