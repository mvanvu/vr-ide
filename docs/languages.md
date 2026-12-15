# Languages

vr-ide colours files with [tree-sitter](https://tree-sitter.github.io/) grammars built into the binary. The table lists each language, the files it is used for by default, and where its grammar comes from. Every grammar is MIT-licensed.

| Language id | Extensions | File names / globs | Grammar source | Version |
|---|---|---|---|---|
| `php` | php, phtml, php3, php4, php5, php7, phps | | crate `tree-sitter-php` | 0.25.2 |
| `php_only` | none (see below) | | crate `tree-sitter-php` (PHP without the surrounding HTML) | 0.25.2 |
| `blade` | | `*.blade.php` | vendored [EmranMR/tree-sitter-blade](https://github.com/EmranMR/tree-sitter-blade), layered on the HTML queries | commit b5291d1 |
| `twig` | twig | | vendored [gbprod/tree-sitter-twig](https://github.com/gbprod/tree-sitter-twig) | commit 2208d2a |
| `javascript` | js, mjs, cjs, jsx | | crate `tree-sitter-javascript` | 0.25.0 |
| `typescript` | ts, mts, cts | | crate `tree-sitter-typescript` | 0.23.2 |
| `tsx` | tsx | | crate `tree-sitter-typescript` | 0.23.2 |
| `vue` | vue | | vendored [tree-sitter-grammars/tree-sitter-vue](https://github.com/tree-sitter-grammars/tree-sitter-vue) | commit ce8011a |
| `html` | html, htm, xhtml | | crate `tree-sitter-html` | 0.23.2 |
| `css` | css | | crate `tree-sitter-css` | 0.25.0 |
| `scss` | scss | | crate `tree-sitter-scss` (CSS queries underneath) | 1.0.0 |
| `dart` | dart | | crate `tree-sitter-dart` | 0.3.0 |
| `go` | go | | crate `tree-sitter-go` | 0.25.0 |
| `python` | py, pyi, pyw | `SConstruct`, `SConscript` | crate `tree-sitter-python` | 0.25.0 |
| `rust` | rs | | crate `tree-sitter-rust` | 0.24.2 |
| `json` | json, jsonc, json5, webmanifest | `.prettierrc`, `.babelrc`, `.eslintrc`, `composer.lock`, `*.code-workspace` | crate `tree-sitter-json` | 0.24.8 |
| `yaml` | yaml, yml | | crate `tree-sitter-yaml` | 0.7.2 |
| `toml` | toml | `Cargo.lock`, `Pipfile`, `poetry.lock` | crate `tree-sitter-toml-ng` | 0.7.0 |
| `markdown` | md, markdown, mdx | | crate `tree-sitter-md` (block grammar) | 0.5.4 |
| `markdown_inline` | none (see below) | | crate `tree-sitter-md` (inline grammar) | 0.5.4 |
| `xml` | xml, xsd, xsl, xslt, svg, plist, rss, atom, csproj, props, targets, xaml | | crate `tree-sitter-xml` (XML grammar) | 0.7.0 |
| `dtd` | dtd | | crate `tree-sitter-xml` (DTD grammar) | 0.7.0 |

Notes:

- `php_only` and `markdown_inline` are halves that other languages embed. They have no extension of their own. To use one for a file, name it in `languages.toml` (see below).
- A longer extension wins over a shorter one (`blade.php` before `php`). A file name or glob wins over an extension.
- Embedded code is coloured in its own language: `<script>` and `<style>` in HTML and Vue, HTML around PHP, fenced code in Markdown.
- An unknown extension opens as plain text.
- A build can leave grammars out with `--no-default-features --features <list>` (see `crates/vr-syntax/Cargo.toml`).

## Changing the mapping: `languages.toml`

Create `~/.config/vr-ide/languages.toml` (or `$VR_IDE_CONFIG_DIR/languages.toml`) to override the built-in table. A new `[id]` table adds a language that uses a built-in grammar.

```toml
# Colour .es6 files as JavaScript (extensions replaces the built-in list, so repeat it).
[javascript]
extensions = ["js", "mjs", "cjs", "jsx", "es6"]

# CakePHP templates are PHP.
[php]
files = ["*.ctp"]

# Colour the snippets in this folder as bare PHP (no `<?php` needed).
[php_only]
files = ["snippet-*.php"]

# A new language backed by an existing grammar.
[jinja]
grammar = "twig"
extensions = ["j2", "jinja"]
```

Fields: `extensions` (without the dot), `files` (exact names or `*` / `?` globs), `aliases` (names
used by embedded code), `grammar` (defaults to the id).

A table you write takes its extensions, file names and aliases away from every other language. A bad table is reported at startup and skipped.

## Large files: `max_highlight_bytes`

`max_highlight_bytes` in `~/.config/vr-ide/settings.toml` (default 10 MiB) is the largest file that is highlighted. A larger file opens as plain text.

```toml
# ~/.config/vr-ide/settings.toml
max_highlight_bytes = 2097152   # 2 MiB
```
