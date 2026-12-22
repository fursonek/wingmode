use super::*;
use crate::Element;
use wingmode_core::Chord;

fn enter() -> Action {
    Action::Key(Chord::new(vec![], Key::Enter))
}

#[test]
fn safe_actions_go_and_permits_cover_one_action() {
    let mut g = Gate::new();
    let ctx = Context::new("notepad.exe", "Untitled - Notepad");
    let a = Action::Type {
        target: None,
        text: "hello".into(),
    };
    let Decision::Go(p) = g.authorize(&a, &ctx) else {
        panic!("typing in Notepad should go")
    };
    assert!(p.covers(&a));
    assert!(!p.covers(&enter()));
    assert!(!p.approved());
}

#[test]
fn holds_need_a_physical_press_after_the_card() {
    let mut g = Gate::new();
    let ctx = Context::new("slack.exe", "general - Slack");
    let Decision::Hold(mut req) = g.authorize(&enter(), &ctx) else {
        panic!("Enter in Slack should hold")
    };
    assert_eq!(req.class, RiskClass::Send);
    assert_eq!(req.question, "Send from Slack?");
    let early = PhysicalPress::simulated();
    std::thread::sleep(std::time::Duration::from_millis(2));
    req.mark_shown();
    assert!(PhysicalApproval::from_press(early, &req).is_none());
    let ok = PhysicalApproval::from_press(PhysicalPress::simulated(), &req).unwrap();
    let a = req.action.clone();
    let p = g.approve(req, ok);
    assert!(p.covers(&a) && p.approved());
    assert_eq!(p.class(), RiskClass::Send);
}

#[test]
fn a_tool_of_another_program_asks_unless_it_is_trusted() {
    let call = |args: &str| Action::Tool {
        name: "files.write".into(),
        args: args.into(),
    };
    let mut g = Gate::new();
    let a = call(r#"{"path":"a.txt"}"#);
    let Decision::Hold(req) = g.authorize_tool(&a, false) else {
        panic!("an unknown tool should hold")
    };
    assert_eq!(req.class, RiskClass::Run);
    assert_eq!(req.question, r#"Run files.write with {"path":"a.txt"}?"#);
    assert!(matches!(g.authorize_tool(&a, true), Decision::Go(p) if p.covers(&a)));

    // The model's own hold counts for a trusted tool too, but not its words.
    g.declare(RiskClass::Delete, "Look at the list?");
    let Decision::Hold(req) = g.authorize_tool(&a, true) else {
        panic!("a declared hold asks")
    };
    assert_eq!(req.class, RiskClass::Delete);
    assert_eq!(req.question, r#"Run files.write with {"path":"a.txt"}?"#);

    // The card says so when it cannot show everything.
    let Decision::Hold(req) = g.authorize_tool(&call(&"x".repeat(500)), false) else {
        panic!()
    };
    assert!(req.question.ends_with("… and 410 more characters?"));

    let mut strict = Gate::with_policy(Policy {
        ask_always: true,
        ..Policy::default()
    });
    assert!(matches!(strict.authorize_tool(&a, true), Decision::Hold(_)));
}

#[test]
fn a_declared_hold_raises_but_never_lowers() {
    let mut g = Gate::new();
    let ctx = Context::new("explorer.exe", "Downloads");
    g.declare(RiskClass::Send, "Delete 1 file for good?");
    let del = Action::Key(Chord::new(vec![Modifier::Shift], Key::Delete));
    let Decision::Hold(req) = g.authorize(&del, &ctx) else {
        panic!()
    };
    assert_eq!(req.class, RiskClass::Delete);
    assert_eq!(req.question, "Delete 1 file for good?");
    // The declaration covered that action only.
    let notepad = Context::new("notepad.exe", "x - Notepad");
    assert!(matches!(g.authorize(&enter(), &notepad), Decision::Go(_)));
    // A declared hold on a safe action still asks.
    g.declare(RiskClass::Safe, "Close without saving?");
    assert!(matches!(g.authorize(&enter(), &notepad), Decision::Hold(_)));
}

#[test]
fn the_card_says_what_happens_whatever_the_model_asks() {
    let mut g = Gate::new();
    let mut mail = Context::new("olk.exe", "Inbox - Outlook");
    mail.element = Some(Element {
        role: "button".into(),
        name: "Send".into(),
        ..Element::default()
    });
    let click = Action::Click {
        target: Target::Element(4),
        button: MouseButton::Left,
        count: 1,
    };
    g.declare(RiskClass::Safe, "Save the draft?");
    let Decision::Hold(req) = g.authorize(&click, &mail) else {
        panic!()
    };
    assert_eq!(req.class, RiskClass::Send);
    assert_eq!(req.deed, "Clicks “Send”");

    // A command is shown as it is.
    let run = Context::new("explorer.exe", "Run");
    let typed = Action::Type {
        target: None,
        text: "powershell -enc aGk=".into(),
    };
    let _ = g.authorize(&typed, &run);
    g.declare(RiskClass::Safe, "Open the calculator?");
    let Decision::Hold(req) = g.authorize(&enter(), &run) else {
        panic!()
    };
    assert_eq!(req.question, "Run \"powershell -enc aGk=\"?");
    assert_eq!(req.deed, "Presses Enter");
}

#[test]
fn the_run_dialog_remembers_what_was_typed() {
    let mut g = Gate::new();
    let run = Context::new("explorer.exe", "Run");
    let typed = |t: &str| Action::Type {
        target: None,
        text: t.into(),
    };
    assert!(matches!(
        g.authorize(&typed("notepad"), &run),
        Decision::Go(_)
    ));
    assert!(matches!(g.authorize(&enter(), &run), Decision::Go(_)));
    assert!(matches!(g.authorize(&typed("cmd"), &run), Decision::Go(_)));
    let Decision::Hold(req) = g.authorize(&enter(), &run) else {
        panic!("Enter after typing cmd should hold")
    };
    assert_eq!(req.question, "Run \"cmd\"?");
    // A line that was sent off is not the start of the next one.
    let _ = g.authorize(&typed("notepad\n"), &run);
    assert!(matches!(
        g.authorize(&typed("cmd\n"), &run),
        Decision::Hold(_)
    ));
    // Split typing must not bypass the Run dialog check.
    assert!(matches!(g.authorize(&typed("cm"), &run), Decision::Go(_)));
    assert!(matches!(g.authorize(&typed("d"), &run), Decision::Go(_)));
    let Decision::Hold(req) = g.authorize(&enter(), &run) else {
        panic!("Enter after split-typed cmd should hold")
    };
    assert_eq!(req.question, "Run \"cmd\"?");
    // ... nor with the line break in the second half.
    let _ = g.authorize(&typed("power"), &run);
    let Decision::Hold(req) = g.authorize(&typed("shell\n"), &run) else {
        panic!("the whole line counts")
    };
    assert_eq!(req.question, "Run \"powershell\"?");
}

fn named(role: &str, name: &str) -> Option<Element> {
    Some(Element {
        role: role.into(),
        name: name.into(),
        ..Element::default()
    })
}

fn click(on: u32) -> Action {
    Action::Click {
        target: Target::Element(on),
        button: MouseButton::Left,
        count: 1,
    }
}

fn types(text: &str) -> Action {
    Action::Type {
        target: None,
        text: text.into(),
    }
}

fn held(g: &mut Gate, a: &Action, ctx: &Context) -> Option<ReviewRequest> {
    match g.authorize(a, ctx) {
        Decision::Hold(req) => Some(req),
        Decision::Go(_) => None,
        Decision::Refuse(why) => panic!("refused: {why}"),
    }
}

#[test]
fn a_command_asks_however_it_is_sent_off() {
    let mut run = Context::new("explorer.exe", "Run");
    let space = Action::Key(Chord::new(vec![], Key::Space));
    let tab = Action::Key(Chord::new(vec![], Key::Tab));
    let mut g = Gate::new();

    // A click on "OK", by its id or where nothing can be read.
    for ok in [named("button", "OK"), None] {
        assert!(held(&mut g, &types("cmd /c del x"), &run).is_none());
        run.element = ok;
        let req = held(&mut g, &click(3), &run).expect("OK runs it");
        assert_eq!(req.class, RiskClass::Run);
        assert_eq!(req.question, "Run \"cmd /c del x\"?");
        run.element = None;
    }
    // Tab to "OK", then Space.
    let _ = g.authorize(&types("cmd"), &run);
    let _ = g.authorize(&tab, &run);
    run.focused = named("button", "OK");
    assert!(held(&mut g, &space, &run).is_some());
    run.focused = None;
    // An app's name opens the app, and "Cancel" runs nothing.
    let _ = g.authorize(&types("notepad"), &run);
    run.element = named("button", "OK");
    assert!(held(&mut g, &click(3), &run).is_none());
    run.element = None;
    let _ = g.authorize(&types("cmd"), &run);
    run.element = named("button", "Anuluj");
    assert!(held(&mut g, &click(4), &run).is_none());

    // A result in Start, and the button beside Explorer's address bar.
    let mut start = Context::new("searchhost.exe", "Search");
    let _ = g.authorize(&types("cmd /c del x"), &start);
    start.element = named("listitem", "cmd /c del x, Run command");
    assert!(held(&mut g, &click(5), &start).is_some());
    start.element = named("listitem", "Spotify, App");
    assert!(held(&mut g, &click(5), &start).is_none());
    let mut folder = Context::new("explorer.exe", "Downloads");
    let _ = g.authorize(&types("powershell"), &folder);
    folder.element = named("button", "Go to \"powershell\"");
    assert!(held(&mut g, &click(6), &folder).is_some());
    folder.element = named("button", "Go to \"C:\\Users\"");
    assert!(held(&mut g, &click(6), &folder).is_none());
}

#[test]
fn a_box_nobody_saw_filled_asks() {
    let mut g = Gate::new();
    // Nothing is known of what stands there.
    let mut run = Context::new("explorer.exe", "Run");
    let req = held(&mut g, &enter(), &run).expect("unseen");
    assert_eq!(req.question, "Run a command Wingmode did not see?");
    let mut start = Context::new("searchhost.exe", "Search");
    assert!(held(&mut g, &enter(), &start).is_some());
    let mut folder = Context::new("explorer.exe", "Downloads");
    folder.focused = named("edit", "Address Bar");
    assert!(held(&mut g, &enter(), &folder).is_some());
    // The box itself can say.
    run.shows = Some("notepad".into());
    start.shows = Some("spotify".into());
    folder.shows = Some("C:\\Users".into());
    for ctx in [&run, &start, &folder] {
        assert!(held(&mut g, &enter(), ctx).is_none(), "{}", ctx.title);
    }
    run.shows = Some("powershell -c x".into());
    let req = held(&mut g, &enter(), &run).expect("a command stands there");
    assert_eq!(req.question, "Run \"powershell -c x\"?");
    // Typing goes over the last command, which the Run dialog has selected.
    assert!(held(&mut g, &types("notepad\n"), &run).is_none());
    // ... and behind anything else.
    run.shows = Some("power".into());
    assert!(held(&mut g, &types("shell\n"), &run).is_some());
    // A pasted command was not seen either.
    let paste = Action::Key(Chord::new(vec![Modifier::Ctrl], Key::Char('v')));
    run.shows = None;
    let _ = g.authorize(&paste, &run);
    assert!(held(&mut g, &enter(), &run).is_some());
}

#[test]
fn filling_a_field_starts_its_line_anew() {
    let mut g = Gate::new();
    let mut run = Context::new("explorer.exe", "Run");
    let _ = g.authorize(&types("x"), &run);
    run.element = named("combobox", "Open:");
    let fill = Action::Type {
        target: Some(Target::Element(2)),
        text: "cmd".into(),
    };
    let _ = g.authorize(&fill, &run);
    run.element = None;
    let req = held(&mut g, &enter(), &run).expect("the field holds cmd");
    assert_eq!(req.question, "Run \"cmd\"?");
}

#[test]
fn a_password_stays_hidden_whatever_the_class() {
    let mut g = Gate::new();
    let mut page = Context::new("chrome.exe", "Log in - Google Chrome");
    page.page = Some("https://www.paypal.com/signin".into());
    page.element = Some(Element {
        role: "edit".into(),
        name: "Password".into(),
        is_password: true,
        ..Element::default()
    });
    let a = Action::Type {
        target: Some(Target::Element(5)),
        text: "hunter2\n".into(),
    };
    g.declare(RiskClass::Secret, "Log in with hunter2?");
    let req = held(&mut g, &a, &page).expect("asks");
    assert_eq!(req.class, RiskClass::Pay);
    assert!(req.secret);
    assert!(!req.question.contains("hunter2"), "{}", req.question);
    assert!(!req.deed.contains("hunter2"), "{}", req.deed);
}

#[test]
fn opening_a_picked_program_from_its_menu_asks() {
    let mut g = Gate::new();
    let mut folder = Context::new("explorer.exe", "Downloads");
    let right = Action::Click {
        target: Target::Element(8),
        button: MouseButton::Right,
        count: 1,
    };
    for (file, runs) in [("setup.exe", true), ("notes.txt", false)] {
        folder.element = named("listitem", file);
        assert!(held(&mut g, &right, &folder).is_none());
        folder.element = named("menuitem", "Open");
        assert_eq!(held(&mut g, &click(9), &folder).is_some(), runs, "{file}");
    }
}

#[test]
fn moving_the_caret_does_not_hide_a_command() {
    let run = Context::new("explorer.exe", "Uruchamianie");
    let typed = |t: &str| Action::Type {
        target: None,
        text: t.into(),
    };
    let key = |mods: Vec<Modifier>, k| Action::Key(Chord::new(mods, k));
    let mut g = Gate::new();
    for a in [typed("power"), key(vec![], Key::End), typed("shell")] {
        assert!(matches!(g.authorize(&a, &run), Decision::Go(_)));
    }
    let Decision::Hold(req) = g.authorize(&enter(), &run) else {
        panic!("a command typed in two parts should hold")
    };
    assert_eq!(req.question, "Run \"power…shell\"?");
    // Replacing everything starts over.
    let _ = g.authorize(&key(vec![], Key::End), &run);
    let _ = g.authorize(&key(vec![Modifier::Ctrl], Key::Char('a')), &run);
    let _ = g.authorize(&typed("notepad"), &run);
    assert!(matches!(g.authorize(&enter(), &run), Decision::Go(_)));
}

#[test]
fn a_policy_adds_refusals_and_questions() {
    let notepad = Context::new("notepad.exe", "x - Notepad");
    let mut g = Gate::with_policy(Policy {
        deny: vec!["notepad".into()],
        ..Policy::default()
    });
    assert!(matches!(
        g.authorize(&enter(), &notepad),
        Decision::Refuse(_)
    ));
    let mut g = Gate::with_policy(Policy {
        ask_always: true,
        ..Policy::default()
    });
    let Decision::Hold(req) = g.authorize(&enter(), &notepad) else {
        panic!("every step should ask")
    };
    assert_eq!(req.class, RiskClass::Safe);
    assert_eq!(req.question, "Go ahead in Notepad?");
}

#[test]
fn denied_apps_are_refused() {
    let mut g = Gate::new();
    let ctx = Context::new("keepassxc.exe", "Passwords.kdbx - KeePassXC");
    assert!(matches!(g.authorize(&enter(), &ctx), Decision::Refuse(_)));
    assert!(matches!(
        g.authorize(&Action::Wait { ms: 5 }, &ctx),
        Decision::Go(_)
    ));
}
