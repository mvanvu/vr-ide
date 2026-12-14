# Roadmap and benchmark

## Built

- Editor, tabs, explorer, command palette, Go to File, find and replace, keymap and settings.
- Syntax highlighting.
- Terminal panel with clickable links.
- Git: gutter, branch, inline blame, blame column.
- SSH connections in the explorer.
- Disk Cleanup.

## Not yet

- LSP (completion, hover, go to definition, diagnostics, rename, format).

## Benchmark

`scripts/bench-startup.sh [project-dir]` builds a release binary and prints the time to first frame
and the memory use.

| Metric (5 000-file project) | Result | Target |
|---|---|---|
| First frame | 23 ms | < 100 ms |
| Max memory | 5 MB | < 60 MB |

- A 100 MB text file: first frame in 145 ms, 210 MB memory.
- A 200 KB Rust file with colours: first frame in 23 ms, 17-18 MB memory.
- The release binary is 18.7 MiB.
