use super::*;

#[test]
fn cancelling_dictation_preserves_typed_drafts() {
    let mut e = Editor::default();
    for draft in ["", "черновик", "draft  "] {
        e.set(draft);
        e.hear("");
        e.hear("hello");
        e.hear("hello world");
        e.cancel_dictation();
        assert_eq!(e.text(), draft);
    }
    e.hear("hello");
    e.insert("!");
    e.cancel_dictation();
    assert_eq!(e.text(), "draft  hello!");
}

#[test]
fn heard_words_grow_in_the_input_beside_what_is_typed() {
    let mut e = Editor::default();
    e.insert("fix");
    e.hear("the");
    assert_eq!(e.text(), "fix the");
    e.hear("the bug");
    assert_eq!(e.text(), "fix the bug");
    // (Edited by hand meanwhile: the new words come after, the edit stays.)
    e.insert("!");
    e.hear("the bug in main");
    assert_eq!(e.text(), "fix the bug! in main");
    assert_eq!(e.forget_heard(), "the bug in main");
    assert_eq!(e.forget_heard(), "");
}

#[test]
fn a_click_puts_the_cursor_where_the_text_is() {
    let mut e = Editor::default();
    e.insert("привет мир\nвторая");
    for (line, col, before) in [(0, 0, ""), (0, 7, "привет "), (0, 99, "привет мир"), (1, 2, "привет мир\nвт")]
    {
        e.click(line, col);
        assert_eq!(&e.text()[..e.cursor], before, "{line}:{col}");
    }
    e.click(5, 0);
    assert_eq!(&e.text()[..e.cursor], "привет мир\nвт", "no such line");
    let mut e = Editor::default();
    e.insert("👩‍💻abc");
    e.click(0, 2);
    assert_eq!(&e.text()[e.cursor..], "abc");
    e.click(0, 1);
    assert_eq!(e.cursor, 0, "the emoji's second cell");
    // (A pasted block is one piece, its lines not lines of what is shown.)
    let mut e = Editor::default();
    e.insert("a ");
    let pasted = "x\n".repeat(40);
    e.paste(&pasted);
    e.insert(" end");
    e.click(0, 3);
    assert_eq!(e.cursor, 2, "before the block");
    let label = e.lines()[0].chars().count() - " end".len();
    e.click(0, label - 1);
    assert_eq!(e.cursor, 2 + pasted.len(), "after it");
    e.click(0, label + 1);
    assert_eq!(&e.text()[e.cursor..], "end");
}

#[test]
fn what_the_mouse_selected_is_replaced_and_deleted() {
    let mut e = Editor::default();
    e.insert("один два три");
    e.click(0, 5);
    e.drag(0, 8);
    assert_eq!(e.selected_text(), Some("два"));
    e.insert("2");
    assert_eq!((e.text(), e.selected_text()), ("один 2 три", None));
    e.undo();
    assert_eq!(e.text(), "один два три");
    // (Dragged leftwards, and over the line's end.)
    e.click(0, 8);
    e.drag(0, 4);
    assert_eq!(e.selected_text(), Some(" два"));
    e.backspace();
    assert_eq!(e.text(), "один три");
    e.click(0, 6);
    e.select_word();
    assert_eq!(e.selected_text(), Some("три"));
    e.delete();
    assert_eq!(e.text(), "один ");
}

#[test]
fn a_selection_takes_a_collapsed_paste_whole() {
    let mut e = Editor::default();
    e.insert("a ");
    let pasted = "x\n".repeat(40);
    e.paste(&pasted);
    e.insert(" end");
    e.click(0, 0);
    e.drag(0, 99);
    assert_eq!(e.selected_text(), Some(e.text()));
    assert_eq!(e.shown_selection(), Some(0..e.display_text().len()));
    e.paste("new");
    assert_eq!(e.display_text(), "new");
}

#[test]
fn a_double_click_beside_a_collapsed_paste_takes_the_word_alone() {
    let mut e = Editor::default();
    e.insert("один");
    e.paste("слово\n".repeat(40).trim_end());
    e.insert("два");
    let shown = e.display_text();
    e.click(0, 2);
    e.select_word();
    assert_eq!((e.selected_text(), e.display_text()), (Some("один"), shown.clone()));
    e.click(0, shown.width() - 1);
    e.select_word();
    assert_eq!((e.selected_text(), e.display_text()), (Some("два"), shown));
}

#[test]
fn a_selection_begun_inside_a_paste_goes_out_of_it() {
    let mut e = Editor::default();
    e.paste(&"слово\n".repeat(40));
    e.insert("конец");
    e.cursor = "сл".len();
    e.drag(40, 3);
    assert_eq!(e.selected_text(), Some(&e.text()["сл".len()..e.text().len() - "ец".len()]));
    let shown = e.display_text();
    assert_eq!(&shown[e.shown_selection().unwrap()], e.selected_text().unwrap());
}

#[test]
fn ctrl_t_switches_the_last_word_and_back() {
    let mut e = Editor::default();
    e.insert("сделай ghbdtn ");
    assert!(e.switch_layout());
    assert_eq!((e.text(), e.cursor), ("сделай привет ", "сделай привет ".len()));
    assert!(e.switch_layout());
    assert_eq!(e.text(), "сделай ghbdtn ");
    let mut empty = Editor::default();
    assert!(!empty.switch_layout());
}

#[test]
fn a_word_in_the_wrong_layout_is_fixed_after_its_space_and_undone_by_ctrl_underscore() {
    let mut e = Editor::default();
    for c in "ghjdthm cargo ".chars() {
        e.insert(&c.to_string());
        if c == ' ' {
            e.fix_layout(usize::MAX);
        }
    }
    assert_eq!(e.text(), "проверь cargo ");
    for (typed, fixed) in
        [("z ghjdthbk ", "я проверил "), ("сделай nfr ", "сделай так "), ("lf ", "да "), ("обнови dnf ", "обнови dnf ")]
    {
        let mut e = Editor::default();
        for c in typed.chars() {
            e.insert(&c.to_string());
            if c == ' ' {
                e.fix_layout(usize::MAX);
            }
        }
        assert_eq!(e.text(), fixed, "{typed}");
    }
    let mut e = Editor::default();
    e.insert("ghbdtn ");
    assert!(!e.fix_layout(1), "pasted, the space alone typed");
    assert!(e.fix_layout(7));
    assert!(e.undo());
    assert_eq!(e.text(), "ghbdtn ", "ctrl+_ takes the switch back");
    for kept in [
        "/review ghbdtn ",
        "!ls ghbdtn ",
        "  !echo ghbdtn ",
        "run `ghbdtn ",
        "run ``ghbdtn ",
        "```\nlet s = \"`\";\nghbdtn ",
    ] {
        let mut e = Editor::default();
        e.insert(kept);
        assert!(!e.fix_layout(usize::MAX), "{kept}");
    }
}

#[test]
fn cut_paste_back_undo_and_stash_work_as_in_claude_code() {
    let mut e = Editor::default();
    e.insert("fix src/main.rs now");
    e.home();
    e.word_right();
    assert_eq!(&e.text()[e.cursor..], " src/main.rs now");
    e.delete_word_forward();
    assert_eq!(e.text(), "fix/main.rs now");
    e.yank();
    assert_eq!(e.text(), "fix src/main.rs now");
    assert!(e.undo());
    assert_eq!(e.text(), "fix/main.rs now");
    e.end();
    e.word_left();
    e.delete_to_end();
    assert_eq!(e.text(), "fix/main.rs ");
    assert_eq!(e.stash(), Some(true));
    assert!(e.is_empty());
    e.insert("other");
    e.set("");
    assert_eq!(e.stash(), Some(false));
    assert_eq!(e.text(), "fix/main.rs ");
    assert_eq!(e.stash(), Some(true));
    assert_eq!(e.stash(), Some(false));
    e.set("");
    assert_eq!(e.stash(), None);
}

#[test]
fn the_history_is_searched_back_from_the_latest_and_a_cleared_prompt_is_kept_in_it() {
    let mut e = Editor::default();
    for text in ["review the pr", "fix a bug", "review it again"] {
        e.insert(text);
        let _ = e.take();
    }
    assert_eq!(e.search("review", None), Some((2, "review it again".into())));
    assert_eq!(e.search("review", Some(2)), Some((0, "review the pr".into())));
    assert_eq!(e.search("review", Some(0)), None);
    e.insert("half a thought");
    e.discard_to_history();
    assert!(e.is_empty());
    e.up();
    assert_eq!(e.text(), "half a thought");
}

#[test]
fn deleting_a_word_after_unicode_whitespace_keeps_utf8_boundaries() {
    let mut e = Editor::default();
    e.insert("hello\u{3000}мир");
    e.delete_word();
    assert_eq!(e.text(), "hello\u{3000}");
    e.delete_word();
    assert!(e.is_empty());
}

#[test]
fn pasted_blocks_are_compact_but_submit_the_full_original_text() {
    let mut e = Editor::default();
    e.insert("review this:\n");
    e.paste("α\r\nβ\r\nγ\r\nδ");
    e.insert(" please");
    assert_eq!(e.display_text(), "review this:\n[Pasted text · 4 lines] please");
    assert_eq!(e.position(), (1, "[Pasted text · 4 lines] please".width()));
    assert_eq!(e.take(), "review this:\nα\nβ\nγ\nδ please");
    assert!(!e.has_pastes());
    e.up();
    assert_eq!(e.text(), "review this:\nα\nβ\nγ\nδ please");
}

#[test]
fn editing_around_multiple_pastes_keeps_their_contents_and_positions() {
    let mut e = Editor::default();
    e.paste(&"a".repeat(201));
    e.paste(&"б".repeat(201));
    e.left();
    e.insert(" between ");
    assert_eq!(e.display_text(), "[Pasted text · 1 lines] between [Pasted text · 1 lines]");
    e.right();
    e.backspace();
    assert_eq!(e.text(), format!("{} between ", "a".repeat(201)));
    e.expand_pastes();
    assert!(!e.has_pastes());
    assert_eq!(e.display_text(), e.text());
}

#[test]
fn deleting_a_collapsed_paste_does_not_delete_neighboring_text() {
    let mut e = Editor::default();
    e.insert("before ");
    e.paste("one\ntwo\nthree\nfour");
    e.left();
    e.insert("prefix ");
    e.delete();
    assert_eq!(e.text(), "before prefix ");
    e.paste("short\npaste");
    assert!(!e.has_pastes());
}

#[test]
fn deleting_to_the_start_of_the_line_takes_a_collapsed_paste_whole() {
    let mut e = Editor::default();
    e.paste("α\nβ\nγ\nδ");
    e.insert(" please");
    assert_eq!(e.display_text(), "[Pasted text · 4 lines] please");
    e.delete_to_start();
    assert_eq!(e.text(), "", "the one line shown is the whole text");
    e.insert("review this:\n");
    e.paste("one\ntwo\nthree\nfour\n");
    e.delete_to_start();
    assert_eq!(e.text(), "review this:\n", "a paste that ends with a line break, and the line before it kept");
    e.paste("one\ntwo\nthree\nfour");
    e.home();
    e.right();
    e.delete_to_start();
    assert_eq!(e.text(), "review this:\none\ntwo\nthree\nour", "a paste the cursor is inside is shown open");
}

#[test]
fn edits_multibyte_text_by_characters() {
    let mut e = Editor::default();
    e.insert("Привет");
    e.left();
    e.backspace();
    assert_eq!(e.text(), "Привт");
    assert_eq!(e.position(), (0, 4));
    e.home();
    e.delete();
    assert_eq!(e.text(), "ривт");
}

#[test]
fn backslash_enter_continues_and_up_moves_between_lines() {
    let mut e = Editor::default();
    e.insert("one\\");
    assert!(e.continues_line());
    e.insert("two");
    assert_eq!(e.text(), "one\ntwo");
    e.up();
    assert_eq!(e.position(), (0, 3));
    assert!(!e.continues_line());
}

#[test]
fn history_recalls_and_returns_to_the_draft() {
    let mut e = Editor::default();
    e.insert("first");
    e.take();
    e.insert("second");
    e.take();
    e.insert("draft");
    e.up();
    assert_eq!(e.text(), "second");
    e.up();
    assert_eq!(e.text(), "first");
    e.down();
    e.down();
    assert_eq!(e.text(), "draft");
}

#[test]
fn a_picture_is_one_piece_of_the_input() {
    let marker = format!("[[image:/my project/.kleene/images/{}.png]]", "a1".repeat(12));
    let mut e = Editor::default();
    e.insert(&format!("{marker} как {marker} "));
    assert_eq!(e.display_text(), "[Image #1] как [Image #2] ");
    assert_eq!(e.position(), (0, 26));
    assert!(!e.has_pastes());
    e.backspace();
    assert!(!e.switch_layout(), "its path is not a word");
    e.backspace();
    assert_eq!(e.text(), format!("{marker} как "));
    e.undo();
    e.delete_word();
    assert_eq!(e.text(), format!("{marker} как "), "a path with a space goes whole");
    e.home();
    e.word_right();
    assert_eq!(e.cursor, marker.len());
    e.word_left();
    assert_eq!(e.cursor, 0);
    e.right();
    assert_eq!(e.cursor, marker.len());
    e.end();
    e.insert("\nabcdefghijkl");
    e.up();
    assert_eq!(e.position(), (0, 12), "up goes by what is shown");
    e.set(&format!("{marker}\nabc"));
    e.up();
    assert_eq!(e.cursor, 0, "never inside it");
    let sent = e.take();
    e.up();
    assert_eq!((e.display_text(), sent), ("[Image #1]\nabc".into(), format!("{marker}\nabc")));
}

#[test]
fn word_and_line_deletion() {
    let mut e = Editor::default();
    e.insert("cargo test -q");
    e.delete_word();
    assert_eq!(e.text(), "cargo test ");
    e.delete_to_start();
    assert_eq!(e.text(), "");
}
