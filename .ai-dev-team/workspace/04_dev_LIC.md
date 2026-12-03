# LIC notes

- Added LICENSE (copied from vr-telex, MIT, Copyright (c) 2026 Mai Vu).
- packaging/deb/copyright: already `Files: *` / `License: MIT` with the full standalone MIT paragraph and the vendored grammar stanzas; no change needed.
- tests/deb/run.sh: already checks `License: MIT` for `Files: *` (line 325) and the MIT text; no change needed.
- README.md: added `License` to the contents line and a final `## License` section (MIT, link to LICENSE, vendored Blade/Twig/Vue grammars MIT per packaging/deb/copyright).
- Not run: tests/deb/run.sh (needs a rebuilt .deb; no cargo per USER-20).
