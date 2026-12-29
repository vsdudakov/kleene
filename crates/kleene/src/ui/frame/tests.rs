use super::*;

fn view(editor: &Editor) -> View<'_> {
    View {
        card: None,
        width: 40,
        height: 24,
        tick: 0,
        editor,
        read_only: None,
        welcome: false,
        listening: false,
        voice: None,
        busy: None,
        permission: None,
        person: None,
        mode: Mode::AcceptEdits,
        effort: Effort::Medium,
        model: "",
        chosen: None,
        plan: "",
        help: false,
        popup: 0,
        flash: None,
        flash_warning: false,
        tray: Vec::new(),
        tray_first: 0,
        clickable: true,
        agents: String::new(),
        aside: false,
        suggestions: Vec::new(),
        tasks: Vec::new(),
        context: Vec::new(),
        unread: Vec::new(),
        queued: Vec::new(),
        tasks_open: false,
        progress: None,
        update: None,
    }
}

#[test]
fn a_red_circle_blinks_at_the_inputs_bottom_right_while_it_listens() {
    let editor = Editor::default();
    let mut v = view(&editor);
    let plain = input_box(&v, 40).0;
    assert!(!plain.last().unwrap().text().contains('●'));
    v.listening = true;
    let (on, off) = (input_box(&v, 40).0, {
        v.tick = 5;
        input_box(&v, 40).0
    });
    let bottom = on.last().unwrap();
    assert!(bottom.text().ends_with("● ─╯") && bottom.text().starts_with('╰'));
    assert_eq!(bottom.width(), plain.last().unwrap().width());
    assert_ne!(bottom.spans[2].style, off.last().unwrap().spans[2].style, "it blinks");
    // (The voice on and waiting: the circle is still, with the word it waits for.)
    v.listening = false;
    v.voice = Some("«клини»");
    let (on, later) = (input_box(&v, 40).0, {
        v.tick = 0;
        input_box(&v, 40).0
    });
    let bottom = on.last().unwrap();
    assert!(bottom.text().ends_with("─ «клини» ● ─╯"), "{}", bottom.text());
    assert_eq!(bottom.width(), plain.last().unwrap().width());
    assert_eq!(bottom.spans[2].style, later.last().unwrap().spans[2].style, "it is still");
}

#[test]
fn the_footer_starts_on_its_first_line_and_takes_one_line_where_it_fits() {
    let editor = Editor::default();
    let mut v = view(&editor);
    assert_eq!(footer(&v, 40).len(), 1, "not before the model is known");
    v.model = "codex";
    let wide = footer(&v, 100);
    assert_eq!(wide.len(), 1, "{:?}", wide.iter().map(Line::text).collect::<Vec<_>>());
    let (left, short) = (left_of(&v, false).text(), left_of(&v, true).text());
    assert!(wide[0].text().starts_with(&left), "{:?}", wide[0].text());
    assert!(wide[0].text().ends_with("model codex · effort medium "));
    v.chosen = Some("codex:gpt-6.2-sol");
    assert!(footer(&v, 120)[0].text().ends_with("model codex → gpt-6.2-sol · effort medium "));
    v.chosen = None;
    v.mode = Mode::Auto;
    let auto = footer(&v, 93);
    assert_eq!(
        auto.len(),
        1,
        "the short mode line beside the model: {:?}",
        auto.iter().map(Line::text).collect::<Vec<_>>()
    );
    assert!(auto[0].text().contains("auto mode on") && auto[0].text().ends_with("model codex · effort medium "));
    v.mode = Mode::AcceptEdits;
    let rows = footer(&v, 40);
    let texts: Vec<String> = rows.iter().map(Line::text).collect();
    assert_eq!(texts.len(), 2);
    let first: String = short.chars().take(8).collect();
    assert!(texts[0].starts_with(&first), "the left on the first line: {texts:?}");
    assert!(texts[0].ends_with("model codex ") && texts[1].ends_with("effort medium "), "{texts:?}");
    assert_eq!((rows[0].width(), rows[1].width()), (40, 40), "both at the right edge");
}

#[test]
fn what_is_left_of_the_plan_is_on_the_footers_line_or_under_it() {
    let editor = Editor::default();
    let plan = "week 19% left, resets in 2d 0h";
    let v = View { model: "claude:auto", plan, ..view(&editor) };
    let texts = |width| footer(&v, width).iter().map(Line::text).collect::<Vec<_>>();
    let wide = texts(140);
    assert_eq!(wide.len(), 1);
    assert!(wide[0].ends_with(&format!("effort medium · {plan} ")), "{wide:?}");
    let usual = texts(80);
    assert_eq!(usual.len(), 2, "{usual:?}");
    assert!(usual[0].ends_with("effort medium ") && usual[1].ends_with(&format!("  {plan} ")), "{usual:?}");
    assert_eq!(texts(40).len(), 3);
    assert!(footer(&v, 20).iter().all(|l| l.width() <= 20));
}

#[test]
fn a_click_is_told_by_the_rows_the_text_is_on() {
    let mut editor = Editor::default();
    editor.insert(&format!("{}\nsecond", "a".repeat(100)));
    let f = frame(&view(&editor));
    let first = f.input[0];
    assert!(first.goes_on && first.line == 0 && first.from == 0);
    assert_eq!((f.input[1].line, f.input[1].from), (0, first.width));
    let last = *f.input.last().unwrap();
    assert!(last.line == 1 && last.from == 0 && !last.goes_on);
    assert!(f.rows[last.row].text().contains("second"));
    assert!(frame(&view(&Editor::default())).input.is_empty());
}

#[test]
fn the_input_box_wraps_and_places_the_cursor() {
    let mut editor = Editor::default();
    editor.insert("Привет");
    let f = frame(&view(&editor));
    let texts: Vec<String> = f.rows.iter().map(Line::text).collect();
    assert!(texts[0].starts_with("╭─") && texts[0].ends_with('╮'));
    assert!(texts[1].starts_with("│ > Привет"));
    assert_eq!(f.cursor, (1, 10));
    assert!(texts[3].starts_with("  ⏵⏵ accept edits"), "{}", texts[3]);
    assert!(f.rows.iter().all(|r| r.width() <= 39));
}

#[test]
fn the_cursor_follows_actual_wraps_and_exactly_full_rows() {
    let mut editor = Editor::default();
    editor.insert(&"a".repeat(31));
    assert_eq!(frame(&view(&editor)).cursor, (2, 4));
    editor.set(&"日".repeat(16));
    assert_eq!(frame(&view(&editor)).cursor, (2, 6));
    editor.left();
    assert_eq!(frame(&view(&editor)).cursor, (2, 4));
}

#[test]
fn long_input_fits_short_and_narrow_terminals_and_keeps_the_cursor_visible() {
    let mut editor = Editor::default();
    editor.insert(&format!("{}end", "line\n".repeat(100)));
    for width in [1, 2, 8, 20, 40] {
        let v = View { width, height: 6, ..view(&editor) };
        let f = frame(&v);
        assert!(f.rows.len() <= 6);
        assert!(usize::from(f.cursor.0) < f.rows.len());
        assert!(f.cursor.1 < width);
        assert!(f.rows.iter().all(|l| l.width() <= usize::from(width)));
        if width >= 20 {
            assert!(f.rows[usize::from(f.cursor.0)].text().contains("end"));
        }
    }
}

#[test]
fn short_permission_view_keeps_the_selected_answer_visible() {
    let editor = Editor::default();
    let permission = Permission {
        id: 1,
        title: "Shell(cargo test)".into(),
        question: "Run it?".into(),
        effect: Effect::Execute,
        preview: None,
        selected: 3,
        plan: false,
        kind: Some("`cargo test *`".into()),
    };
    let v = View { height: 5, permission: Some(&permission), ..view(&editor) };
    let f = frame(&v);
    assert!(f.rows.len() <= 5);
    assert!(f.rows[usize::from(f.cursor.0)].text().contains("4. No (esc)"));
    assert_eq!(permission.chosen(2, Mode::Manual), (None, Answer::AlwaysKind));
    assert_eq!(permission.chosen(3, Mode::Manual), (None, Answer::No { say: None }));
}

#[test]
fn the_answers_turn_on_the_mode_they_name() {
    let mut p = Permission {
        id: 1,
        title: "Update(a.rs)".into(),
        question: String::new(),
        effect: Effect::Change,
        preview: None,
        selected: 0,
        plan: false,
        kind: None,
    };
    assert_eq!(p.chosen(1, Mode::Manual), (Some(Mode::AcceptEdits), Answer::Always));
    assert_eq!(p.chosen(1, Mode::Auto), (None, Answer::Always), "never a step back from auto");
    p.plan = true;
    assert_eq!(p.chosen(0, Mode::Plan), (Some(Mode::Auto), Answer::Yes));
    assert_eq!(p.chosen(1, Mode::Plan), (Some(Mode::Manual), Answer::Yes));
    assert_eq!(p.chosen(2, Mode::Plan), (None, Answer::No { say: None }));
}

#[test]
fn a_paste_is_shown_as_one_block_with_an_expansion_hint() {
    let mut editor = Editor::default();
    editor.paste(&"source line\n".repeat(120));
    let f = frame(&view(&editor));
    let text = f.rows.iter().map(Line::text).collect::<Vec<_>>().join("\n");
    assert!(text.contains("Pasted text · 120 lines"));
    assert!(text.contains("ctrl+o"));
    assert!(!text.contains("source line"));
    assert!(f.rows.len() <= 5);
}

#[test]
fn waiting_for_an_answer_stops_the_clock() {
    let mut busy = Busy::new();
    busy.started = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
    busy.waiting_since = Instant::now().checked_sub(Duration::from_secs(4));
    assert_eq!(busy.working().as_secs(), 6);
    let rows = busy_rows(&busy, &view(&Editor::default()), 80).0;
    assert_eq!(rows[0].text(), "⏸ Waiting for your answer… (6s working)");
    busy.answered();
    assert_eq!(busy.waited.as_secs(), 4);
}

#[test]
fn queued_messages_show_above_the_input_in_order() {
    let editor = Editor::default();
    let queued = vec!["first thing".to_string(), "second thing".to_string()];
    let unread = vec!["a message longer than the forty columns there are\nwith\nfive\nlines\nin all".to_string()];
    let v = View { unread, queued, ..view(&editor) };
    let texts: Vec<String> = frame(&v).rows.iter().map(Line::text).collect();
    // (As the conversation shows a message, two lines of it, and under it what it waits for. What waits takes
    // a third of the screen and no more: the rest is counted.)
    assert!(texts[0].starts_with("> a message") && texts[0].ends_with('…'), "{texts:?}");
    assert!(frame(&v).rows.iter().all(|row| row.width() <= 40), "{texts:?}");
    assert_eq!(texts[1], "  with ", "{texts:?}");
    assert!(texts[2].starts_with("  └ Queued · awaiting delivery"), "{texts:?}");
    assert_eq!(texts[4], "> first thing ", "{texts:?}");
    assert!(texts[5].starts_with("  └ Queued · starts when this turn"), "{texts:?}");
    assert_eq!(texts[7], "  +1 more queued", "{texts:?}");
    assert!(texts[8].starts_with("╭─"), "{texts:?}");
    let wide = View { width: 100, height: 60, ..v };
    let texts: Vec<String> = frame(&wide).rows.iter().map(Line::text).collect();
    assert_eq!(texts[2], "  └ Queued · awaiting delivery · 3 more lines", "{texts:?}");
    assert_eq!(texts[8], "  └ Queued · starts when this turn ends", "{texts:?}");
}

#[test]
fn the_keys_shown_for_a_question_mark_are_in_columns_and_none_is_cut() {
    for width in [40, 80, 100, 160] {
        let rows = columns(SHORTCUTS, width);
        assert!(rows.iter().all(|row| row.width() <= width && !row.text().ends_with('…')), "{width}");
        assert_eq!(rows.len(), SHORTCUTS.len().div_ceil(((width - 2) / 34).max(1)), "{width}");
    }
    // (Each column begins where the one above it does.)
    let texts: Vec<String> = columns(SHORTCUTS, 110).iter().map(Line::text).collect();
    let before = |text: &str, item: &str| crate::text::width(&text[..text.find(item).unwrap()]);
    assert_eq!(before(&texts[0], "shift+tab"), before(&texts[1], "esc to"), "{texts:?}");
    assert_eq!(before(&texts[0], "↓ answer"), before(&texts[4], "ctrl+b"), "{texts:?}");
}

#[test]
fn the_task_list_is_one_row_until_it_is_opened_and_never_takes_the_input_its_room() {
    let editor = Editor::default();
    let tasks: Vec<(String, bool)> = (0..30).map(|i| (format!("step {i}"), i < 3)).collect();
    let v = View { tasks, progress: Some(40), ..view(&editor) };
    let f = frame(&v);
    assert_eq!(f.rows[0].text(), "  ▸ 3/30 · · 40% step 3");
    assert!(f.rows[1].text().starts_with("╭─"), "one row, then the input");
    assert!(f.targets.contains(&(0, Target::Tasks)), "a click opens it");
    let open = frame(&View { tasks_open: true, ..v });
    let texts: Vec<String> = open.rows.iter().map(Line::text).collect();
    assert_eq!(texts[0], "  ▾ 3/30");
    // (What is done is the first to be left out; a third of the screen, and the input is still there.)
    assert!(texts[1].contains("step 3") && texts[8] == "     … +23 more", "{texts:?}");
    assert!(texts[9].starts_with("╭─"), "{texts:?}");
    let done = View { tasks: vec![("a".into(), true)], ..view(&editor) };
    assert_eq!(frame(&done).rows[0].text(), "  ▸ 1/1 · all done");
}

#[test]
fn a_call_that_runs_long_says_it_can_go_to_the_background() {
    let editor = Editor::default();
    let said = |busy: &Busy| {
        busy_rows(busy, &view(&editor), 80).0.iter().any(|r| r.text().contains("to run in the background"))
    };
    let mut busy = Busy::new();
    busy.started = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
    busy.tool = Some("Shell(make)".into());
    assert!(!said(&busy), "it cannot go there");
    busy.waits_from = Some(Duration::from_secs(58));
    assert!(!said(&busy), "it has only begun");
    busy.waits_from = Some(Duration::from_secs(50));
    assert!(said(&busy));
    busy.wait();
    assert!(!said(&busy), "it waits for the person");
}

#[test]
fn the_update_row_does_not_steal_or_shift_a_tray_click() {
    let editor = Editor::default();
    let f =
        frame(&View { update: Some("2.0"), tray: vec![Line::plain("main"), Line::plain("worker")], ..view(&editor) });
    let row = f.rows.iter().position(|l| l.text() == "main").unwrap();
    assert_eq!(f.targets, [(row - 1, Target::Update), (row, Target::Agent(0)), (row + 1, Target::Agent(1))]);
}

#[test]
fn a_running_command_shows_its_last_line_and_opens_its_log() {
    let editor = Editor::default();
    let mut busy = Busy::new();
    busy.tool = Some("Shell(make)".into());
    busy.log = (1..=15).map(|i| format!("step {i} of a build that says a great deal about itself")).collect();
    let tray = vec![Line::plain("main conversation"), Line::plain("agent")];
    let v = View { busy: Some(&busy), tray, ..view(&editor) };
    let f = frame(&v);
    let texts: Vec<String> = f.rows.iter().map(Line::text).collect();
    assert!(texts[1].starts_with("  ⎿  step 15") && texts[1].ends_with("…  · ctrl+o"), "{texts:?}");
    assert!(f.rows.iter().all(|r| r.width() < 40), "{texts:?}");
    let wide = frame(&View { width: 100, busy: Some(&busy), ..view(&editor) });
    assert!(wide.rows[1].text().ends_with("  · click or ctrl+o to expand"));
    // (The command's name and its line open the log; each row of the tray shows its agent.)
    let agent = texts.iter().position(|t| t == "agent").unwrap();
    assert_eq!(
        f.targets,
        [(0, Target::Log), (1, Target::Log), (agent - 1, Target::Agent(0)), (agent, Target::Agent(1))]
    );
    let keys = View { width: 100, clickable: false, ..v };
    assert!(frame(&keys).rows[1].text().ends_with("· ctrl+o to expand"));

    busy.log_open = true;
    let v = View { busy: Some(&busy), ..view(&editor) };
    let f = frame(&v);
    let texts: Vec<String> = f.rows.iter().map(Line::text).collect();
    // (Half of the 24 rows at most.)
    assert!(texts[1].starts_with("  ⎿  step 4 ") && texts[12].starts_with("     step 15"), "{texts:?}");
    assert_eq!(texts[13], "     click or ctrl+o to collapse");
    assert_eq!(f.targets.len(), 14);
}

#[test]
fn compact_help_and_selected_usage_fit_a_split_terminal() {
    let editor = Editor::default();
    let mut v = View { width: 46, height: 14, help: true, model: "claude", ..view(&editor) };
    let lines = frame(&v).rows.iter().map(Line::text).collect::<Vec<_>>();
    assert!(lines.iter().any(|s| s.contains("Voice off · Ctrl+F")));
    assert!(lines.last().unwrap().contains("Esc close"));
    assert!(!lines.iter().any(|s| s.contains("agents") || s.contains("interrupt") || s.contains("voice on or off")));
    v.help = false;
    assert!(!frame(&v).rows.iter().any(|line| line.text().contains("Voice off")));
    v.welcome = true;
    assert!(frame(&v).rows.iter().any(|line| line.text().contains("Voice off · Ctrl+F")));
    v.welcome = false;
    v.suggestions = super::super::slash::suggestions("/");
    v.popup = 1;
    let lines = frame(&v).rows.iter().map(Line::text).collect::<Vec<_>>();
    assert!(lines.iter().any(|s| s.starts_with("❯ /review") && s.contains("review changes")));
    assert!(lines.last().unwrap().contains("/review [description | PR | --base ref]"));
}

#[test]
fn typing_a_slash_lists_the_commands() {
    let mut editor = Editor::default();
    editor.insert("/e");
    let v = View { suggestions: super::super::slash::suggestions("/e"), ..view(&editor) };
    let texts: Vec<String> = frame(&v).rows.iter().map(Line::text).collect();
    assert!(texts[3].starts_with("❯ /effort"));
    assert!(texts[4].trim_start().starts_with("/exit"));
}
