use std::fs;
use std::path::PathBuf;

use vr_config::{ConfigWarning, Context, KeyChord, KeyCode, Keymap, Mods, Settings};

fn chord(s: &str) -> KeyChord {
    s.parse()
        .unwrap_or_else(|e| panic!("{s:?} should parse: {e}"))
}

fn write_user(contents: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("user.toml");
    fs::write(&path, contents).expect("write user file");
    (dir, path)
}

/// Keyset v2 (T21, D261, spec 01_spec_T21.md): every default key, (context, key, command).
/// Each command has exactly this one key. Built-in keys (cursor movement, typing, tab, the
/// read-mode `space` sequences) are not in the keymap.
const KEYSET_V2: &[(&str, &str, &str)] = &[
    // Edit mode (editor table; refused with the read-mode hint in read mode).
    ("editor", "ctrl+z", "edit.undo"),
    ("editor", "ctrl+y", "edit.redo"),
    ("editor", "ctrl+x", "edit.cut"),
    ("editor", "ctrl+v", "edit.paste"),
    ("editor", "ctrl+d", "edit.delete_line"),
    ("editor", "ctrl+l", "edit.duplicate_line"),
    ("editor", "ctrl+up", "edit.move_line_up"),
    ("editor", "ctrl+down", "edit.move_line_down"),
    ("editor", "ctrl+/", "edit.toggle_comment"),
    ("editor", "shift+tab", "edit.outdent"),
    ("editor", "escape", "editor.read_mode"),
    ("editor", "ctrl+i", "editor.edit_mode"),
    // Both modes.
    ("editor", "ctrl+a", "edit.select_all"),
    ("editor", "ctrl+c", "edit.copy"),
    ("editor", "ctrl+f", "find.open"),
    ("editor", "f4", "find.next"),
    ("editor", "shift+f4", "find.prev"),
    ("editor", "ctrl+r", "find.replace_open"),
    ("global", "ctrl+shift+f", "search.workspace_folder"),
    ("global", "ctrl+shift+s", "file.save_as"),
    ("global", "ctrl+shift+r", "search.replace_workspace_folder"),
    ("global", "ctrl+s", "file.save"),
    ("global", "ctrl+o", "file.open"),
    ("global", "ctrl+p", "file.goto"),
    ("global", "ctrl+n", "explorer.new_file"),
    ("global", "ctrl+w", "file.close"),
    ("editor", "ctrl+g", "nav.goto_line"),
    ("global", "f9", "tab.next"),
    ("global", "shift+f9", "tab.prev"),
    ("global", "ctrl+e", "explorer.toggle_focus"),
    ("global", "ctrl+b", "explorer.focus"),
    ("global", "ctrl+k", "explorer.reveal"),
    ("global", "ctrl+h", "explorer.toggle_hidden"),
    ("global", "ctrl+f6", "explorer.toggle_ignored"),
    ("global", "ctrl+`", "terminal.toggle"),
    ("global", "shift+f12", "terminal.hide"),
    ("global", "f8", "terminal.next"),
    ("global", "shift+f8", "terminal.prev"),
    ("global", "ctrl+f8", "terminal.grow"),
    ("global", "ctrl+f9", "terminal.shrink"),
    ("global", "ctrl+f7", "terminal.toggle_position"),
    ("global", "f11", "terminal.full_screen"),
    ("global", "shift+f2", "editor.toggle_blame"),
    ("global", "f1", "app.palette"),
    ("global", "ctrl+q", "app.quit"),
    // AI panel (D7, run 4 key table).
    ("global", "f12", "ai.toggle"),
    ("global", "ctrl+f12", "ai.new"),
    ("global", "f3", "focus.editor"),
    // The welcome screen's Add workspace button (run 7, D2).
    ("global", "shift+f1", "workspace.add_workspace"),
    ("global", "f7", "ai.next"),
    ("global", "shift+f7", "ai.prev"),
    // AI changes (D8).
    ("global", "f6", "ai.changes"),
    ("global", "f5", "ai.keep"),
    ("global", "shift+f5", "ai.revert"),
    // HU-0: clear the active claude session's context now.
    ("global", "shift+f6", "ai.clear_context"),
    ("global", "ctrl+f11", "team.import_board"),
    ("global", "ctrl+f1", "remote.connect"),
    ("ai", "ctrl+f8", "ai.grow"),
    ("ai", "ctrl+f9", "ai.shrink"),
    // Explorer focus. ctrl+n there asks File / Folder first (user change to the spec).
    ("explorer", "f2", "explorer.rename"),
    ("explorer", "ctrl+n", "explorer.new"),
    ("explorer", "delete", "explorer.delete"),
    ("explorer", "ctrl+c", "explorer.copy"),
    ("explorer", "ctrl+x", "explorer.cut"),
    ("explorer", "ctrl+shift+s", "explorer.search_folder"),
    ("explorer", "ctrl+shift+r", "explorer.replace_folder"),
    ("explorer", "ctrl+v", "explorer.paste"),
];

/// Keys the spec removed (T21 "Removed"; ctrl+f2 by the user's later change; f3 / shift+f3,
/// ctrl+f4 and ctrl+f12 by D279 / D280): bound nowhere. ctrl+f7, kept free for T19, is the
/// panel position key now. ctrl+i came back as the edit key (D30); ctrl+f1 came back as SSH:
/// Connect to Host (R28d).
const REMOVED_V2: &[&str] = &[
    "ctrl+]", "ctrl+u", "ctrl+t", "shift+f3", "ctrl+f2", "ctrl+f3", "ctrl+f5", "ctrl+f4",
];

/// Every command name the plan's registry lists, plus the M5 reserved one.
const KNOWN: &[&str] = &[
    "workspace.add_workspace",
    "app.quit",
    "app.palette",
    "file.save",
    "file.save_as",
    "file.close",
    "file.open",
    "tab.next",
    "tab.prev",
    "edit.undo",
    "edit.redo",
    "edit.copy",
    "edit.cut",
    "edit.paste",
    "edit.select_all",
    "edit.delete_line",
    "edit.duplicate_line",
    "edit.move_line_up",
    "edit.move_line_down",
    "edit.indent",
    "edit.outdent",
    "edit.toggle_comment",
    "editor.edit_mode",
    "editor.read_mode",
    "nav.goto_line",
    "file.reload",
    "explorer.toggle",
    "explorer.toggle_focus",
    "explorer.focus",
    "explorer.reveal",
    "explorer.new",
    "explorer.new_file",
    "explorer.new_folder",
    "explorer.rename",
    "explorer.copy",
    "explorer.cut",
    "explorer.paste",
    "explorer.move",
    "explorer.delete",
    "explorer.toggle_ignored",
    "explorer.search_folder",
    "explorer.replace_folder",
    "explorer.goto_file",
    "explorer.toggle_hidden",
    "file.goto",
    "find.open",
    "find.next",
    "find.prev",
    "find.replace_open",
    "find.replace_one",
    "find.replace_all",
    "search.project",
    "search.next_result",
    "search.prev_result",
    "search.replace_project",
    "search.workspace_folder",
    "search.replace_workspace_folder",
    "focus.cycle",
    "focus.editor",
    "terminal.toggle",
    "terminal.next",
    "terminal.prev",
    "terminal.grow",
    "terminal.hide",
    "terminal.shrink",
    "terminal.toggle_position",
    "terminal.full_screen",
    "terminal.new",
    "terminal.close",
    "editor.toggle_blame",
    "ai.toggle",
    "ai.new",
    "ai.next",
    "ai.prev",
    "ai.grow",
    "ai.shrink",
    "ai.changes",
    "ai.keep",
    "ai.revert",
    "ai.clear_context",
    "team.import_board",
    "remote.connect",
];

#[test]
fn parse_chords() {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::NONE
    };
    let cases: &[(&str, KeyCode, Mods)] = &[
        (
            "ctrl+shift+f",
            KeyCode::Char('f'),
            Mods {
                ctrl: true,
                shift: true,
                alt: false,
            },
        ),
        (
            "alt+up",
            KeyCode::Up,
            Mods {
                alt: true,
                ..Mods::NONE
            },
        ),
        ("ctrl+pagedown", KeyCode::PageDown, ctrl),
        ("ctrl+/", KeyCode::Char('/'), ctrl),
        ("ctrl+`", KeyCode::Char('`'), ctrl),
        ("ctrl+]", KeyCode::Char(']'), ctrl),
        ("ctrl+[", KeyCode::Char('['), ctrl),
        (
            "shift+alt+down",
            KeyCode::Down,
            Mods {
                shift: true,
                alt: true,
                ctrl: false,
            },
        ),
        ("f1", KeyCode::F(1), Mods::NONE),
        ("f12", KeyCode::F(12), Mods::NONE),
        (
            "shift+f3",
            KeyCode::F(3),
            Mods {
                shift: true,
                ..Mods::NONE
            },
        ),
        ("pageup", KeyCode::PageUp, Mods::NONE),
        ("delete", KeyCode::Delete, Mods::NONE),
        ("ctrl+space", KeyCode::Char(' '), ctrl),
        ("enter", KeyCode::Enter, Mods::NONE),
        ("escape", KeyCode::Esc, Mods::NONE),
        // Case and whitespace are not significant; letters are stored lowercase.
        (" Ctrl + S ", KeyCode::Char('s'), ctrl),
        (
            "ctrl+plus",
            KeyCode::Char('='),
            Mods {
                shift: true,
                ..ctrl
            },
        ),
    ];
    for (s, code, mods) in cases {
        let k: KeyChord = chord(s);
        assert_eq!(k.code, *code, "code of {s:?}");
        assert_eq!(k.mods, *mods, "mods of {s:?}");
    }
    for bad in [
        "",
        "ctrl+",
        "+",
        "ctrl+shift",
        "hyper+a",
        "f0",
        "f25",
        "ab",
        "ctrl+ctrl+a",
    ] {
        assert!(bad.parse::<KeyChord>().is_err(), "{bad:?} must not parse");
    }
}

#[test]
fn display_roundtrip() {
    for s in [
        "ctrl+shift+f",
        "alt+up",
        "ctrl+pagedown",
        "ctrl+/",
        "ctrl+`",
        "ctrl+]",
        "shift+alt+down",
        "f12",
        "pageup",
        "delete",
        "ctrl+space",
        "ctrl+plus",
        "ctrl+shift+alt+enter",
    ] {
        let k = chord(s);
        let shown = k.to_string();
        assert_eq!(chord(&shown), k, "{s:?} -> {shown:?}");
    }
    assert_eq!(chord("shift+ctrl+P").to_string(), "ctrl+shift+p");
    assert_eq!(chord("ctrl+ ").to_string(), "ctrl+space");
}

#[test]
fn chord_new_normalizes_uppercase_letters() {
    // Terminals report ctrl+shift+z as an uppercase 'Z'; the keymap stores lowercase.
    let k = KeyChord::new(
        KeyCode::Char('Z'),
        Mods {
            ctrl: true,
            shift: true,
            alt: false,
        },
    );
    assert_eq!(k, chord("ctrl+shift+z"));
}

#[test]
fn defaults_load_without_user_file() {
    let (km, warnings) = Keymap::load(None);
    assert!(warnings.is_empty(), "{warnings:?}");
    // T21: each command has exactly this one key, in this context.
    for &(ctx, k, cmd) in KEYSET_V2 {
        let ctx = Context::from_name(ctx).unwrap();
        assert_eq!(km.command_for_in(ctx, &chord(k)), Some(cmd), "{ctx} {k}");
        assert_eq!(km.keys_for(cmd), [chord(k)], "{cmd} has one key");
    }
    // Nothing is bound that the table does not list (the terminal table repeats ctrl+`, D8, and
    // f1, D279, and ctrl+f7 / ctrl+f8 / ctrl+f9, FR-17, FR-24, and ctrl+n / ctrl+w, D330, and
    // f11, D118-1).
    for (ctx, k, cmd) in km.bindings() {
        let listed = KEYSET_V2.iter().any(|&(c, key, command)| {
            Context::from_name(c) == Some(ctx) && chord(key) == *k && command == cmd
        });
        let terminal_repeat = ctx == Context::Terminal
            && [
                ("ctrl+`", "terminal.toggle"),
                ("f1", "app.palette"),
                ("ctrl+f7", "terminal.toggle_position"),
                ("ctrl+f8", "terminal.grow"),
                ("ctrl+f9", "terminal.shrink"),
                ("f11", "terminal.full_screen"),
                ("ctrl+n", "terminal.new"),
                ("ctrl+w", "terminal.close"),
                ("f12", "ai.toggle"),
                ("ctrl+f12", "ai.new"),
            ]
            .iter()
            .any(|&(key, command)| chord(key) == *k && command == cmd);
        // The [ai] table repeats the global keys a focused session keeps for vr-ide (ui-spec
        // "Key plumbing").
        let ai_repeat = ctx == Context::Ai
            && [
                ("f1", "app.palette"),
                ("f3", "focus.editor"),
                ("f6", "ai.changes"),
                ("f7", "ai.next"),
                ("shift+f7", "ai.prev"),
                ("f12", "ai.toggle"),
                ("ctrl+f12", "ai.new"),
                ("shift+f6", "ai.clear_context"),
                ("ctrl+`", "terminal.toggle"),
            ]
            .iter()
            .any(|&(key, command)| chord(key) == *k && command == cmd);
        assert!(
            listed || terminal_repeat || ai_repeat,
            "{ctx} {k} = {cmd} is not in the T21 table"
        );
    }
    // AC-21d: removed keys are free everywhere.
    for k in REMOVED_V2 {
        for ctx in [Context::Editor, Context::Explorer, Context::Global] {
            assert_eq!(km.command_for_in(ctx, &chord(k)), None, "{ctx} {k}");
        }
    }
    // Commands that lost their key run from the palette (Replace in Project left ctrl+r, D22).
    for cmd in [
        "search.project",
        "search.next_result",
        "search.prev_result",
        "find.replace_one",
        "find.replace_all",
        "explorer.new_folder",
        "edit.indent",
        "focus.cycle",
        "file.reload",
        "search.replace_project",
    ] {
        assert!(km.keys_for(cmd).is_empty(), "{cmd} has no key");
    }
    // Explorer-only keys act in the explorer and not in the editor.
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("f2")),
        Some("explorer.rename")
    );
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("delete")),
        Some("explorer.delete")
    );
    assert_eq!(km.command_for(&chord("f2")), None);
    assert_eq!(km.command_for(&chord("delete")), None);
    // Context bindings shadow global/editor ones; globals still reach the explorer.
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("ctrl+c")),
        Some("explorer.copy")
    );
    assert_eq!(km.command_for(&chord("ctrl+c")), Some("edit.copy"));
    // D108: VS Code's explorer cut; the editor keeps edit.cut.
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("ctrl+x")),
        Some("explorer.cut")
    );
    assert_eq!(km.command_for(&chord("ctrl+x")), Some("edit.cut"));
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("ctrl+s")),
        Some("file.save")
    );
    // D8/D230: a focused terminal gets every key except ctrl+` and f1 (D279: the command window
    // opens from the terminal too).
    assert_eq!(
        km.command_for_in(Context::Terminal, &chord("f1")),
        Some("app.palette")
    );
    assert_eq!(
        km.command_for_in(Context::Terminal, &chord("shift+f1")),
        None
    );
    assert_eq!(km.command_for_in(Context::Terminal, &chord("alt+q")), None);
    assert_eq!(km.command_for_in(Context::Terminal, &chord("ctrl+s")), None);
    // M5 (D185): ctrl+` toggles the panel everywhere, in a focused terminal too; ctrl+space
    // (the legacy NUL) is not bound in the terminal. Only ctrl+` is reserved there.
    for ctx in [Context::Editor, Context::Explorer, Context::Terminal] {
        assert_eq!(
            km.command_for_in(ctx, &chord("ctrl+`")),
            Some("terminal.toggle")
        );
    }
    assert_eq!(km.command_for_in(Context::Terminal, &chord("alt+t")), None);
    assert_eq!(
        km.command_for_in(Context::Terminal, &chord("ctrl+space")),
        None
    );
    // Defaults validate clean against the M1-M3 registry (reserved names are accepted).
    assert!(km.validate(KNOWN).is_empty(), "{:?}", km.validate(KNOWN));
}

#[test]
fn missing_user_file_is_not_a_warning() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (km, warnings) = Keymap::load(Some(&dir.path().join("keymap.toml")));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save"));
}

#[test]
fn user_overrides_single_key() {
    let (_d, path) = write_user("\"ctrl+s\" = \"file.save_as\"\n");
    let (defaults, _) = Keymap::load(None);
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save_as"));
    // Nothing else changed.
    let mut a: Vec<_> = defaults
        .bindings()
        .filter(|(_, k, _)| **k != chord("ctrl+s"))
        .map(|(c, k, v)| (c, k.clone(), v.to_owned()))
        .collect();
    let mut b: Vec<_> = km
        .bindings()
        .filter(|(_, k, _)| **k != chord("ctrl+s"))
        .map(|(c, k, v)| (c, k.clone(), v.to_owned()))
        .collect();
    a.sort_by_key(|(c, k, v)| (*c, k.to_string(), v.clone()));
    b.sort_by_key(|(c, k, v)| (*c, k.to_string(), v.clone()));
    assert_eq!(a, b);
}

#[test]
fn ac5_unquoted_key_like_the_spec_example_resolves() {
    // AC-5 writes the binding without TOML quotes; the loader accepts it.
    let (_d, path) = write_user(
        "# my keys\nctrl+s = \"file.save\"\nctrl+= = \"edit.indent\"\n[explorer]\nshift+delete = \"explorer.delete\"\n",
    );
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save"));
    assert_eq!(km.command_for(&chord("ctrl+plus")), None);
    assert_eq!(
        km.command_for(&KeyChord::new(
            KeyCode::Char('='),
            Mods {
                ctrl: true,
                ..Mods::NONE
            }
        )),
        Some("edit.indent")
    );
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("shift+delete")),
        Some("explorer.delete")
    );
}

#[test]
fn when_field_form_binds_in_context() {
    let (_d, path) =
        write_user("\"ctrl+alt+r\" = { command = \"explorer.reveal\", when = \"explorer\" }\n");
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("ctrl+alt+r")),
        Some("explorer.reveal")
    );
    assert_eq!(km.command_for(&chord("ctrl+alt+r")), None);
}

#[test]
fn user_unbinds_with_empty_string() {
    let (_d, path) = write_user("\"ctrl+q\" = \"\"\n[explorer]\n\"f2\" = \"\"\n");
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(km.command_for(&chord("ctrl+q")), None);
    assert_eq!(km.command_for_in(Context::Explorer, &chord("f2")), None);
    assert!(km.keys_for("app.quit").is_empty());
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save"));
}

#[test]
fn unknown_command_reported() {
    let (_d, path) = write_user("\"ctrl+k\" = \"file.saev\"\n");
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(
        warnings.is_empty(),
        "load itself does not know the registry"
    );
    let w = km.validate(KNOWN);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        matches!(&w[0], ConfigWarning::UnknownCommand { key, command, .. }
        if key == "ctrl+k" && command == "file.saev")
    );
    let text = w[0].to_string();
    assert!(
        text.contains("ctrl+k") && text.contains("file.saev"),
        "{text}"
    );
}

#[test]
fn bad_entries_reported_rest_kept() {
    let (_d, path) = write_user(
        "\"ctrl+\" = \"file.save\"\n\"ctrl+k\" = 3\n\"ctrl+j\" = \"edit.indent\"\n[sidebar]\n\"f2\" = \"x\"\n",
    );
    let (km, warnings) = Keymap::load(Some(&path));
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(
        warnings
            .iter()
            .any(|w| matches!(w, ConfigWarning::InvalidKey { key, .. } if key == "ctrl+"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| matches!(w, ConfigWarning::InvalidValue { key, .. } if key == "ctrl+k"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| matches!(w, ConfigWarning::UnknownContext { name, .. } if name == "sidebar"))
    );
    assert_eq!(km.command_for(&chord("ctrl+j")), Some("edit.indent"));
}

#[test]
fn malformed_toml_reported_defaults_kept() {
    let (_d, path) = write_user("\"ctrl+s\" = \"file.save_as\"\n[[[ not toml\n");
    let (km, warnings) = Keymap::load(Some(&path));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(matches!(&warnings[0], ConfigWarning::Malformed { file, .. } if *file == path));
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save"));
    let (defaults, _) = Keymap::load(None);
    assert_eq!(km.bindings().count(), defaults.bindings().count());

    let (_d2, spath) = write_user("tab_width = [\n");
    let (settings, w) = Settings::load(Some(&spath));
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(settings, Settings::default());
}

#[test]
fn keys_for_lists_all_bindings() {
    let (km, _) = Keymap::load(None);
    let mut palette: Vec<String> = km
        .keys_for("app.palette")
        .iter()
        .map(ToString::to_string)
        .collect();
    palette.sort();
    assert_eq!(palette, ["f1"]);
    let redo: Vec<String> = km
        .keys_for("edit.redo")
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(redo, ["ctrl+y"]);
    assert!(km.keys_for("no.such").is_empty());
}

#[test]
fn settings_defaults_and_override() {
    let (s, w) = Settings::load(None);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s, Settings::default());
    assert_eq!(s.tab_width, 4);
    assert!(s.insert_spaces);
    assert_eq!(s.scrollback, 10_000);
    assert_eq!(s.terminal_height_percent, 40);
    let names: Vec<&str> = s.ai_tools.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["claude", "codex", "gemini", "aider", "cursor-agent"]
    );
    assert_eq!(s.ai_tools[0].command, "claude");
    assert_eq!(s.ai_tools[0].continue_args, ["--continue"]);
    assert_eq!(s.ai_tools[0].resume_args, ["--resume"]);
    assert_eq!(s.ai_tools[1].continue_args, ["resume", "--last"]);
    assert_eq!(s.ai_tools[1].resume_args, ["resume"]);
    assert!(s.ai_tools[2].continue_args.is_empty() && s.ai_tools[2].resume_args.is_empty());
    assert_eq!(s.ai_width_percent, 40);

    let (_d, path) = write_user(
        "tab_width = 2\nshow_hidden = false\nbogus = 1\ntheme = 7\n\n[[ai_tools]]\nname = \"aider\"\ncommand = \"aider\"\nargs = [\"--no-auto-commits\"]\n",
    );
    let (s2, w2) = Settings::load(Some(&path));
    assert_eq!(s2.tab_width, 2);
    assert!(!s2.show_hidden);
    assert_eq!(s2.theme, s.theme, "bad value keeps the default");
    assert_eq!(s2.insert_spaces, s.insert_spaces);
    assert_eq!(s2.ai_tools.len(), 1);
    assert_eq!(s2.ai_tools[0].args, ["--no-auto-commits"]);
    assert!(s2.ai_tools[0].continue_args.is_empty());
    assert_eq!(w2.len(), 2, "{w2:?}");
    assert!(
        w2.iter()
            .any(|w| matches!(w, ConfigWarning::UnknownSetting { key, .. } if key == "bogus"))
    );
    assert!(
        w2.iter()
            .any(|w| matches!(w, ConfigWarning::InvalidValue { key, .. } if key == "theme"))
    );
}

/// M5: the terminal panel height is a share of the screen, 10..=90 %.
#[test]
fn terminal_height_percent_is_bounded() {
    let (_d, path) = write_user("terminal_height_percent = 60\n");
    assert_eq!(Settings::load(Some(&path)).0.terminal_height_percent, 60);
    for bad in ["0", "5", "95", "-1", "\"big\""] {
        let (_d, path) = write_user(&format!("terminal_height_percent = {bad}\n"));
        let (s, w) = Settings::load(Some(&path));
        assert_eq!(s.terminal_height_percent, 40, "{bad}");
        assert!(
            w.iter().any(|w| matches!(w, ConfigWarning::InvalidValue { key, .. } if key == "terminal_height_percent")),
            "{bad}: {w:?}"
        );
    }
}

/// T19 (D227): the panel position is bottom or right (bottom by default) and its width on the
/// right a share of the editor column, 10..=90 %; a bad value keeps the default with a warning.
#[test]
fn terminal_position_and_width_are_checked() {
    use vr_config::TerminalPosition;
    let s = Settings::default();
    assert_eq!(s.terminal_position, TerminalPosition::Bottom);
    assert_eq!(s.terminal_width_percent, 40);
    let (_d, path) = write_user("terminal_position = \"right\"\nterminal_width_percent = 55\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.terminal_position, TerminalPosition::Right);
    assert_eq!(s.terminal_width_percent, 55);
    for (key, bad) in [
        ("terminal_position", "\"left\""),
        ("terminal_position", "\"Right\""),
        ("terminal_position", "1"),
        ("terminal_width_percent", "9"),
        ("terminal_width_percent", "91"),
        ("terminal_width_percent", "\"wide\""),
    ] {
        let (_d, path) = write_user(&format!("{key} = {bad}\n"));
        let (s, w) = Settings::load(Some(&path));
        assert_eq!(s, Settings::default(), "{key} = {bad}");
        assert!(
            w.iter()
                .any(|w| matches!(w, ConfigWarning::InvalidValue { key: k, .. } if k == key)),
            "{key} = {bad}: {w:?}"
        );
    }
    // /set takes the word as typed and checks it the same way.
    let d = Settings::default();
    let right = d.with_value("terminal_position", "right").unwrap();
    assert_eq!(right.terminal_position, TerminalPosition::Right);
    assert!(d.with_value("terminal_position", "left").is_err());
    let wide = d.with_value("terminal_width_percent", "90").unwrap();
    assert_eq!(wide.terminal_width_percent, 90);
    assert_eq!(
        d.with_value("terminal_width_percent", "95").unwrap_err(),
        "terminal_width_percent must be between 10 and 90"
    );
    assert_eq!(
        d.value_text("terminal_position").as_deref(),
        Some("\"bottom\"")
    );
}

/// D214: a legacy terminal's NUL toggles the panel from inside a terminal unless the user asks
/// for it to reach the program.
#[test]
fn terminal_pass_nul_defaults_to_off() {
    assert!(!Settings::load(None).0.terminal_pass_nul);
    let (_d, path) = write_user("terminal_pass_nul = true\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(s.terminal_pass_nul);
}

/// M7-4a: inline blame is off until the user turns it on; `/set` and the file both know it.
#[test]
fn git_inline_blame_defaults_to_off_and_is_settable() {
    assert!(!Settings::load(None).0.git_inline_blame);
    assert!(Settings::names().contains(&"git_inline_blame".to_string()));
    let (_d, path) = write_user("git_inline_blame = true\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(s.git_inline_blame);
    let off = s.with_value("git_inline_blame", "false").unwrap();
    assert!(!off.git_inline_blame);
}

#[test]
fn unquoted_keys_with_quote_or_brace_parse() {
    let (_d, path) = write_user(
        "ctrl+' = \"edit.indent\"\nctrl+{ = \"edit.outdent\"\nctrl+\" = { command = \"explorer.reveal\", when = \"explorer\" }\nctrl+s = \"file.save_as\"\n",
    );
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(km.command_for(&chord("ctrl+'")), Some("edit.indent"));
    assert_eq!(km.command_for(&chord("ctrl+{")), Some("edit.outdent"));
    assert_eq!(
        km.command_for_in(Context::Explorer, &chord("ctrl+\"")),
        Some("explorer.reveal")
    );
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save_as"));
}

#[test]
fn same_chord_twice_in_one_context_is_reported() {
    let (_d, path) = write_user(
        "\"ctrl+s\" = \"file.save\"\n\"ctrl+S\" = \"file.save_as\"\n[explorer]\n\"f2\" = \"explorer.rename\"\n\"F2\" = \"explorer.move\"\n[editor]\n\"ctrl+s\" = \"file.save\"\n",
    );
    let (km, warnings) = Keymap::load(Some(&path));
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    let texts: Vec<String> = warnings.iter().map(ToString::to_string).collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("\"ctrl+s\"") && t.contains("\"ctrl+S\"") && t.contains("global")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("\"f2\"") && t.contains("\"F2\"") && t.contains("explorer")),
        "{texts:?}"
    );
    // One of the two bindings is kept; the editor binding of ctrl+s is a different context.
    let global = km.command_for_in(Context::Global, &chord("ctrl+s"));
    assert!(matches!(global, Some("file.save") | Some("file.save_as")));
    assert_eq!(km.command_for(&chord("ctrl+s")), Some("file.save"));
}

/// D250: keys are single keys; there are no sequences and no leader. A key with a space in it
/// ("ctrl+d f", "leader f") is an invalid key, reported and skipped.
#[test]
fn a_key_sequence_is_an_invalid_key() {
    let (_d, path) = write_user(
        "\"leader f\" = \"file.reload\"\n\"ctrl+d f\" = \"file.save\"\n\"f5\" = \"file.reload\"\n",
    );
    let (km, w) = Keymap::load(Some(&path));
    let mut invalid: Vec<&String> = w
        .iter()
        .filter_map(|w| match w {
            ConfigWarning::InvalidKey { key, .. } => Some(key),
            _ => None,
        })
        .collect();
    invalid.sort();
    assert_eq!(invalid, ["ctrl+d f", "leader f"], "{w:?}");
    assert_eq!(w.len(), 2, "{w:?}");
    assert_eq!(km.command_for(&chord("f5")), Some("file.reload"));
    assert_eq!(km.command_for(&chord("ctrl+d")), Some("edit.delete_line"));
}

/// D250: the leader_key setting is gone; a user file that still sets it gets the usual
/// unknown-setting warning.
#[test]
fn leader_key_is_not_a_setting() {
    let (_d, path) = write_user("leader_key = \"ctrl+d\"\n");
    let (_, w) = Settings::load(Some(&path));
    assert!(
        matches!(w.as_slice(), [ConfigWarning::UnknownSetting { key, .. }] if key == "leader_key"),
        "{w:?}"
    );
}

/// The keymap examples in docs/keymap.md and the README parse without a warning and name real
/// commands (review: documented syntax must be valid).
#[test]
fn documented_keymap_examples_are_valid() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut blocks = Vec::new();
    for doc in ["docs/keymap.md", "README.md"] {
        let text = fs::read_to_string(format!("{root}/{doc}")).unwrap();
        let mut rest = text.as_str();
        while let Some(start) = rest.find("```toml\n") {
            let body = &rest[start + 8..];
            let end = body.find("```").unwrap();
            let block = &body[..end];
            let is_keymap = doc == "docs/keymap.md" || block.contains("keymap.toml");
            if is_keymap {
                blocks.push((doc, block.to_string()));
            }
            rest = &body[end + 3..];
        }
    }
    assert!(blocks.len() >= 2, "{blocks:?}");
    for (doc, block) in blocks {
        let (_d, path) = write_user(&block);
        let (km, w) = Keymap::load(Some(&path));
        assert!(w.is_empty(), "{doc}: {w:?}\n{block}");
        assert!(km.validate(KNOWN).is_empty(), "{doc}: {block}");
    }
}

/// FR-25 (D320): a logged-in SSH session takes the whole window unless the user turns it off;
/// `/set` and the file both know the setting.
#[test]
fn ssh_fullscreen_defaults_to_on_and_is_settable() {
    assert!(Settings::load(None).0.ssh_fullscreen);
    let (_d, path) = write_user("ssh_fullscreen = false\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.ssh_fullscreen);
    assert!(Settings::names().contains(&"ssh_fullscreen".to_string()));
    let s = Settings::default()
        .with_value("ssh_fullscreen", "false")
        .unwrap();
    assert!(!s.ssh_fullscreen);
}

/// D-WS2-25: the newest install runs unless the user turns it off.
#[test]
fn prefer_newest_install_defaults_to_on_and_is_settable() {
    assert!(Settings::load(None).0.prefer_newest_install);
    let (_d, path) = write_user("prefer_newest_install = false\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.prefer_newest_install);
    assert!(Settings::names().contains(&"prefer_newest_install".to_string()));
}

/// A focused AI session (ui-spec "Key plumbing"): its own table, no global fallback, so every
/// other key reaches the agent; f5 / shift+f5 and ctrl letters are not taken.
#[test]
fn ai_context_keeps_only_its_table() {
    let (km, warnings) = Keymap::load(None);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(Context::from_name("ai"), Some(Context::Ai));
    for (k, cmd) in [
        ("f1", "app.palette"),
        ("f3", "focus.editor"),
        ("f6", "ai.changes"),
        ("f7", "ai.next"),
        ("shift+f7", "ai.prev"),
        ("f12", "ai.toggle"),
        ("ctrl+f12", "ai.new"),
        ("ctrl+f8", "ai.grow"),
        ("ctrl+f9", "ai.shrink"),
        ("shift+f6", "ai.clear_context"),
        ("ctrl+`", "terminal.toggle"),
    ] {
        assert_eq!(km.command_for_in(Context::Ai, &chord(k)), Some(cmd), "{k}");
    }
    for k in [
        "f5", "shift+f5", "ctrl+w", "ctrl+n", "ctrl+c", "ctrl+s", "f8", "ctrl+f7",
    ] {
        assert_eq!(km.command_for_in(Context::Ai, &chord(k)), None, "{k}");
    }
    // A focused terminal gains f12 and ctrl+f12 and still keeps f3 / f7 for its program.
    assert_eq!(
        km.command_for_in(Context::Terminal, &chord("f12")),
        Some("ai.toggle")
    );
    assert_eq!(
        km.command_for_in(Context::Terminal, &chord("ctrl+f12")),
        Some("ai.new")
    );
    for k in ["f3", "f6", "f7", "shift+f7"] {
        assert_eq!(km.command_for_in(Context::Terminal, &chord(k)), None, "{k}");
    }
    // Users may add keys to [ai].
    let (_d, path) = write_user("[ai]\n\"ctrl+f6\" = \"ai.prev\"\n");
    let (km, warnings) = Keymap::load(Some(&path));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        km.command_for_in(Context::Ai, &chord("ctrl+f6")),
        Some("ai.prev")
    );
}

/// `ai_tools` entries: a name the panel can show, a command, no repeats; an old user file's
/// `ai_presets` list still applies as `ai_tools`.
#[test]
fn ai_tools_are_checked_and_ai_presets_still_read() {
    let (_d, path) = write_user(
        "[[ai_presets]]\nname = \"claude\"\ncommand = \"/opt/claude/bin/claude\"\nargs = [\"--verbose\"]\n",
    );
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.ai_tools.len(), 1);
    assert_eq!(s.ai_tools[0].command, "/opt/claude/bin/claude");
    assert!(s.ai_tools[0].continue_args.is_empty());
    for bad in [
        "[[ai_tools]]\nname = \"\"\ncommand = \"x\"\n",
        "[[ai_tools]]\nname = \"a b\"\ncommand = \"x\"\n",
        "[[ai_tools]]\nname = \"x\"\ncommand = \"\"\n",
        "[[ai_tools]]\nname = \"x\"\ncommand = \"x\"\n[[ai_tools]]\nname = \"x\"\ncommand = \"y\"\n",
        "ai_width_percent = 95\n",
    ] {
        let (_d, path) = write_user(bad);
        let (s, w) = Settings::load(Some(&path));
        assert_eq!(w.len(), 1, "{bad}: {w:?}");
        assert_eq!(s, Settings::default(), "{bad}");
    }
}

#[test]
fn ai_auto_switch_defaults_and_override() {
    let (s, w) = Settings::load(None);
    assert!(w.is_empty(), "{w:?}");
    assert!(s.ai_auto_switch);
    assert_eq!(s.ai_auto_switch_prompt, "Continue where you left off.");

    let (_d, path) = write_user("ai_auto_switch = false\nai_auto_switch_prompt = \"go on\"\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.ai_auto_switch);
    assert_eq!(s.ai_auto_switch_prompt, "go on");

    let too_long = "x".repeat(201);
    let bad = [
        "a\\u0007b".to_string(),
        "two\\nlines".to_string(),
        String::new(),
        too_long,
    ];
    for prompt in bad {
        let (_d, path) = write_user(&format!("ai_auto_switch_prompt = \"{prompt}\"\n"));
        let (s, w) = Settings::load(Some(&path));
        assert_eq!(s.ai_auto_switch_prompt, "Continue where you left off.");
        assert!(
            matches!(w.as_slice(), [ConfigWarning::InvalidValue { key, .. }] if key == "ai_auto_switch_prompt"),
            "{prompt:?}: {w:?}"
        );
    }
    let ok = "y".repeat(200);
    let (_d, path) = write_user(&format!("ai_auto_switch_prompt = \"{ok}\"\n"));
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.ai_auto_switch_prompt, ok);
}

#[test]
fn ai_auto_clear_defaults_and_range() {
    let (s, w) = Settings::load(None);
    assert!(w.is_empty(), "{w:?}");
    assert!(s.ai_auto_clear);
    assert_eq!(s.ai_auto_clear_context_left, 15);

    let (_d, path) = write_user("ai_auto_clear = false\nai_auto_clear_context_left = 0\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.ai_auto_clear);
    assert_eq!(s.ai_auto_clear_context_left, 0);

    for bad in ["51", "-1", "\"10\""] {
        let (_d, path) = write_user(&format!("ai_auto_clear_context_left = {bad}\n"));
        let (s, w) = Settings::load(Some(&path));
        assert_eq!(s.ai_auto_clear_context_left, 15, "{bad}");
        assert!(
            matches!(w.as_slice(), [ConfigWarning::InvalidValue { key, .. }] if key == "ai_auto_clear_context_left"),
            "{bad}: {w:?}"
        );
    }
}

/// D203: vr-ide has no away mode any more. Its old keys in a user's settings.toml are read
/// without a warning, no setting of it is left in the defaults, and no key runs `ai.away` or the
/// ai-dev-team shortcuts (palette only).
#[test]
fn the_retired_away_settings_and_key_are_gone() {
    let (_d, path) = write_user("ai_auto_away = false\nai_auto_away_minutes = 1440\n");
    let (_, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(!vr_config::DEFAULT_SETTINGS.contains("ai_auto_away"));
    let (km, _) = Keymap::load(None);
    for cmd in ["ai.away", "ai.team_hangs_up", "ai.team_iam_back"] {
        assert!(km.keys_for(cmd).is_empty(), "{cmd}");
    }
    assert!(km.bindings().all(|(_, _, c)| c != "ai.away"));
}

/// P4-6 (D130): AI sessions may edit every open local workspace by default; off restores the
/// prompts.
#[test]
fn ai_edit_all_workspaces_defaults_on() {
    let (s, w) = Settings::load(None);
    assert!(w.is_empty(), "{w:?}");
    assert!(s.ai_edit_all_workspaces);
    assert!(Settings::default().ai_edit_all_workspaces);

    let (_d, path) = write_user("ai_edit_all_workspaces = false\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.ai_edit_all_workspaces);

    let (_d, path) = write_user("ai_edit_all_workspaces = \"no\"\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(s.ai_edit_all_workspaces, "a bad value keeps the default");
    assert!(
        matches!(w.as_slice(), [ConfigWarning::InvalidValue { key, .. }] if key == "ai_edit_all_workspaces"),
        "{w:?}"
    );
}

#[test]
fn font_settings_defaults_valid_and_invalid() {
    let (s, w) = Settings::load(None);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.font_family, "");
    assert_eq!((s.font_size, s.line_height), (11.0, 1.2));

    let (_d, path) =
        write_user("font_family = \"JetBrains Mono\"\nfont_size = 14.5\nline_height = 1.5\n");
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.font_family, "JetBrains Mono");
    assert_eq!((s.font_size, s.line_height), (14.5, 1.5));

    for (line, key) in [
        ("font_size = 5.9", "font_size"),
        ("font_size = 72.5", "font_size"),
        ("line_height = 0.9", "line_height"),
        ("line_height = 2.1", "line_height"),
        ("font_size = nan", "font_size"),
        ("font_size = inf", "font_size"),
        ("line_height = -1.0", "line_height"),
        ("line_height = nan", "line_height"),
        ("font_family = \"a\\nb\"", "font_family"),
    ] {
        let (_d, path) = write_user(&format!("{line}\n"));
        let (s, w) = Settings::load(Some(&path));
        assert_eq!(s.font_family, "", "{line}");
        assert_eq!((s.font_size, s.line_height), (11.0, 1.2), "{line}");
        assert!(
            matches!(w.as_slice(), [ConfigWarning::InvalidValue { key: k, .. }] if k == key),
            "{line}: {w:?}"
        );
    }
    let long = "f".repeat(101);
    let (_d, path) = write_user(&format!("font_family = \"{long}\"\n"));
    let (s, w) = Settings::load(Some(&path));
    assert_eq!(s.font_family, "");
    assert!(
        matches!(w.as_slice(), [ConfigWarning::InvalidValue { key, .. }] if key == "font_family"),
        "{w:?}"
    );
    let ok = "f".repeat(100);
    let (_d, path) = write_user(&format!("font_family = \"{ok}\"\n"));
    let (s, w) = Settings::load(Some(&path));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.font_family, ok);
}

#[test]
fn ctrl_or_alt_with_a_shifted_symbol_is_the_shift_chord_of_its_base_key() {
    assert_eq!(chord("ctrl+{"), chord("ctrl+shift+["));
    assert_eq!(chord("ctrl+\""), chord("ctrl+shift+'"));
    assert_eq!(chord("alt+!"), chord("shift+alt+1"));
    assert_eq!(chord("ctrl+shift+{"), chord("ctrl+shift+["));
    assert_eq!(chord("ctrl+{").to_string(), "ctrl+shift+[");
    // Typing is untouched: no ctrl or alt, no normalisation.
    assert_eq!(chord("?").mods, Mods::NONE);
    assert_eq!(chord("shift+?").code, KeyCode::Char('?'));
}

/// Like VS Code, the explorer lists dotfiles and gitignored paths (dimmed) by default.
#[test]
fn explorer_shows_hidden_and_ignored_by_default() {
    let s = Settings::default();
    assert!(s.show_hidden);
    assert!(s.show_ignored);
}
