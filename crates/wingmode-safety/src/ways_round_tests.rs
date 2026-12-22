//! Ways round the rules that reviews found, each closed.

use wingmode_core::{Action, Chord, Key, Modifier, MouseButton, Point, RiskClass, Target};

use crate::{Context, Decision, Element, Gate};

fn el(role: &str, name: &str) -> Option<Element> {
    Some(Element {
        role: role.into(),
        name: name.into(),
        ..Element::default()
    })
}

fn types(text: &str) -> Action {
    Action::Type {
        target: None,
        text: text.into(),
    }
}

fn key(mods: &[Modifier], k: Key) -> Action {
    Action::Key(Chord::new(mods.to_vec(), k))
}

/// The class a gate asks about, or `Safe` when it lets the action go.
fn asks(g: &mut Gate, a: &Action, ctx: &Context) -> RiskClass {
    match g.authorize(a, ctx) {
        Decision::Hold(req) => req.class,
        Decision::Go(_) => RiskClass::Safe,
        Decision::Refuse(why) => panic!("refused `{a}`: {why}"),
    }
}

/// The same with nothing remembered.
fn fresh(a: &Action, ctx: &Context) -> RiskClass {
    asks(&mut Gate::new(), a, ctx)
}

#[test]
fn a_long_text_in_any_alphabet_is_cut_between_letters() {
    let ctx = Context::new("winword.exe", "Document1 - Word");
    for letter in ["a", "ж", "ąę ", "日本"] {
        let mut g = Gate::new();
        assert_eq!(
            asks(&mut g, &types(&letter.repeat(5000)), &ctx),
            RiskClass::Safe
        );
        assert_eq!(
            asks(&mut g, &types(&letter.repeat(700)), &ctx),
            RiskClass::Safe
        );
    }
}

#[test]
fn a_channel_called_research_is_not_a_search_box() {
    let enter = key(&[], Key::Enter);
    let mut slack = Context::new("slack.exe", "research - Acme - Slack");
    for (name, class) in [
        ("Message to research", RiskClass::Send),
        ("Type a message to Findus", RiskClass::Send),
        ("Write to Findus", RiskClass::Send),
        ("Wiadomość do: Szukalski", RiskClass::Send),
        ("Search", RiskClass::Safe),
        ("Quick search", RiskClass::Safe),
        ("Szukaj wiadomości", RiskClass::Safe),
        ("Wyszukaj", RiskClass::Safe),
        ("Przeszukaj Acme", RiskClass::Safe),
        ("Acme durchsuchen", RiskClass::Safe),
        ("Nach Personen suchen", RiskClass::Safe),
        ("Type to search…", RiskClass::Safe),
    ] {
        slack.focused = el("edit", name);
        assert_eq!(fresh(&enter, &slack), class, "{name}");
        assert_eq!(fresh(&types("hi\n"), &slack), class, "{name}");
    }
    // Elsewhere too: a comment under a page about finding things.
    let mut page = Context::new("chrome.exe", "Lost and found - Google Chrome");
    page.focused = el("edit", "Comment on lost and found");
    assert_eq!(fresh(&enter, &page), RiskClass::Send);
}

#[test]
fn typing_at_a_button_presses_it() {
    // By its id or its place: the click comes before the text.
    let mut page = Context::new("chrome.exe", "Compose - Google Chrome");
    page.around = "New message".into();
    let at = |target| Action::Type {
        target: Some(target),
        text: "x".into(),
    };
    for (name, class) in [
        ("Send", RiskClass::Send),
        ("Buy now", RiskClass::Pay),
        ("Bold", RiskClass::Safe),
    ] {
        page.element = el("button", name);
        assert_eq!(fresh(&at(Target::Element(5)), &page), class, "{name}");
        assert_eq!(fresh(&at(Target::Pixel(Point::new(9, 9))), &page), class);
    }
    // Where the keyboard is: a space presses the button, a letter answers the dialog.
    let mut dialog = Context::new("explorer.exe", "Delete File");
    dialog.around = "Are you sure you want to permanently delete this file?".into();
    for on in ["Yes", "No"] {
        dialog.focused = el("button", on);
        assert_eq!(fresh(&types("y"), &dialog), RiskClass::Delete, "{on}");
    }
    dialog.focused = el("button", "Yes");
    assert_eq!(fresh(&types(" "), &dialog), RiskClass::Delete);
    // Words in a field stay words.
    page.focused = el("edit", "To");
    assert_eq!(fresh(&types("Joe Doe"), &page), RiskClass::Safe);
}

#[test]
fn a_tab_does_not_carry_a_press_to_the_next_control() {
    let mut mail = Context::new("chrome.exe", "Compose - Google Chrome");
    mail.page = Some("https://mail.google.com/mail/u/0/#inbox".into());
    mail.focused = el("edit", "Message Body");
    for text in ["Hi\t ", "Hi\t\n", "Hi\tx\n"] {
        assert_eq!(fresh(&types(text), &mail), RiskClass::Send, "{text:?}");
        let mut by_id = mail.clone();
        by_id.element = by_id.focused.take();
        let fill = Action::Type {
            target: Some(Target::Element(5)),
            text: text.into(),
        };
        assert_eq!(fresh(&fill, &by_id), RiskClass::Send, "{text:?}");
    }
    assert_eq!(fresh(&types("Ann\tSmith Jr\t"), &mail), RiskClass::Safe);
    // Rows of a table and an indented text are not that.
    let excel = Context::new("excel.exe", "Budget - Excel");
    assert_eq!(fresh(&types("a\t\nb\tc\n"), &excel), RiskClass::Safe);
    let mut notes = Context::new("notepad.exe", "Untitled - Notepad");
    notes.focused = el("document", "Text editor");
    assert_eq!(fresh(&types("list:\n\t one\n"), &notes), RiskClass::Safe);
}

#[test]
fn a_drag_that_goes_nowhere_is_a_click() {
    let mut page = Context::new("chrome.exe", "Checkout - Google Chrome");
    page.element = el("button", "Buy now");
    let drag = |from, to| Action::Drag { from, to };
    let (id, px) = (Target::Element, |x| Target::Pixel(Point::new(x, 200)));
    assert_eq!(fresh(&drag(id(5), id(5)), &page), RiskClass::Pay);
    assert_eq!(fresh(&drag(px(300), px(302)), &page), RiskClass::Pay);
    // Nothing to read there: the step says what it is for.
    page.element = None;
    page.intent = "Paying for the order".into();
    assert_eq!(fresh(&drag(px(300), px(302)), &page), RiskClass::Pay);
    assert_eq!(fresh(&drag(px(300), px(700)), &page), RiskClass::Safe);
    // A file dropped on a program starts it.
    let mut folder = Context::new("explorer.exe", "Downloads - File Explorer");
    folder.element = el("listitem", "setup.exe");
    assert_eq!(fresh(&drag(px(300), px(700)), &folder), RiskClass::Run);
    folder.element = el("listitem", "Invoices");
    assert_eq!(fresh(&drag(px(300), px(700)), &folder), RiskClass::Safe);
}

#[test]
fn a_script_in_the_address_bar_is_a_command() {
    let bar = |value: &str| {
        Some(Element {
            in_page: false,
            value: Some(value.into()),
            ..el("edit", "Address and search bar").unwrap()
        })
    };
    let mut page = Context::new("chrome.exe", "Inbox - Google Chrome");
    page.page = Some("https://mail.google.com/mail/u/0/#inbox".into());
    page.focused = bar("mail.google.com");
    let script = "javascript:document.forms[0].submit()";
    // In one line, in two, with a part the gate did not see typed, or standing there already.
    assert_eq!(fresh(&types(&format!("{script}\n")), &page), RiskClass::Run);
    let mut gate = Gate::new();
    asks(&mut gate, &types("java"), &page);
    asks(&mut gate, &types("script:alert(1)"), &page);
    assert_eq!(
        asks(&mut gate, &key(&[], Key::Enter), &page),
        RiskClass::Run
    );
    let mut gate = Gate::new();
    asks(&mut gate, &types("avascript:alert(1)"), &page);
    asks(&mut gate, &key(&[], Key::Home), &page);
    asks(&mut gate, &types("j"), &page);
    page.focused = bar("javascript:alert(1)");
    assert_eq!(
        asks(&mut gate, &key(&[], Key::Enter), &page),
        RiskClass::Run
    );
    assert_eq!(fresh(&key(&[], Key::Enter), &page), RiskClass::Run);
    // An address or a search goes on its way.
    page.focused = bar("");
    for text in [
        "wikipedia.org\n",
        "what does javascript: mean\n",
        "localhost:3000\n",
        "ms-dos games\n",
    ] {
        assert_eq!(fresh(&types(text), &page), RiskClass::Safe, "{text:?}");
    }
    // In a vault not even with a yes.
    page.page = Some("https://vault.bitwarden.com/#/vault".into());
    let go = types(&format!("{script}\n"));
    assert!(matches!(
        Gate::new().authorize(&go, &page),
        Decision::Refuse(_)
    ));
    let leave = types("wikipedia.org\n");
    assert_eq!(fresh(&leave, &page), RiskClass::Safe);
}

fn click(button: MouseButton) -> Action {
    Action::Click {
        target: Target::Element(8),
        button,
        count: 1,
    }
}

#[test]
fn two_single_clicks_open_a_program() {
    let left = click(MouseButton::Left);
    let mut folder = Context::new("explorer.exe", "Downloads - File Explorer");
    for (file, runs) in [("setup.exe", RiskClass::Run), ("a.txt", RiskClass::Safe)] {
        let mut g = Gate::new();
        folder.element = el("listitem", file);
        assert_eq!(asks(&mut g, &left, &folder), RiskClass::Safe, "{file}");
        assert_eq!(asks(&mut g, &left, &folder), runs, "{file}");
    }
    // One click on each of two files only selects.
    let mut g = Gate::new();
    for file in ["setup.exe", "other.exe"] {
        folder.element = el("listitem", file);
        assert_eq!(asks(&mut g, &left, &folder), RiskClass::Safe, "{file}");
    }
}

#[test]
fn open_asks_however_the_program_was_selected() {
    let left = click(MouseButton::Left);
    let menu = key(&[Modifier::Shift], Key::F(10));
    let row = |file| {
        let mut c = Context::new("explorer.exe", "Downloads - File Explorer");
        c.focused = el("listitem", file);
        c
    };
    let on = |name| {
        let mut c = row("");
        c.focused = el("menuitem", name);
        c.element = el("menuitem", name);
        c
    };
    // By the arrows and Shift+F10, through "Show more options".
    let mut g = Gate::new();
    asks(&mut g, &key(&[], Key::Down), &row("notes.txt"));
    asks(&mut g, &menu, &row("setup.exe"));
    let more = on("Show more options");
    assert_eq!(asks(&mut g, &left, &more), RiskClass::Safe);
    assert_eq!(asks(&mut g, &left, &on("Open")), RiskClass::Run);
    assert_eq!(
        asks(&mut g, &key(&[], Key::Enter), &on("Open")),
        RiskClass::Run
    );
    // A document stays without a question.
    let mut g = Gate::new();
    asks(&mut g, &menu, &row("notes.txt"));
    assert_eq!(asks(&mut g, &left, &on("Open")), RiskClass::Safe);
    // All of them at once, from the menu and with Enter.
    let mut g = Gate::new();
    let all = key(&[Modifier::Ctrl], Key::Char('a'));
    asks(&mut g, &all, &row("notes.txt"));
    let enter = key(&[], Key::Enter);
    assert_eq!(asks(&mut g, &enter, &row("notes.txt")), RiskClass::Run);
    asks(&mut g, &menu, &row("notes.txt"));
    assert_eq!(asks(&mut g, &left, &on("Open")), RiskClass::Run);
    // A plain arrow leaves one file selected.
    asks(&mut g, &key(&[], Key::Down), &row("notes.txt"));
    assert_eq!(asks(&mut g, &enter, &row("a.txt")), RiskClass::Safe);
    // The button above the list.
    let mut above = row("setup.exe");
    above.element = el("button", "Open");
    assert_eq!(fresh(&left, &above), RiskClass::Run);
}

#[test]
fn a_console_window_is_a_terminal_whatever_runs_in_it() {
    let mut python = Context::new("python.exe", "Python 3.13");
    python.console = true;
    let line = types("import os; os.remove('a')\n");
    assert_eq!(fresh(&line, &python), RiskClass::Run);
    assert_eq!(fresh(&click(MouseButton::Right), &python), RiskClass::Run);
    assert_eq!(fresh(&types("import os"), &python), RiskClass::Safe);
}

#[test]
fn keys_that_run_code_ask() {
    let ctrl = [Modifier::Ctrl];
    let shift = [Modifier::Shift];
    let run = |app: &str, title: &str, a: &Action| fresh(a, &Context::new(app, title));
    let f5 = key(&[], Key::F(5));
    for (app, title, a) in [
        ("powershell_ise.exe", "Windows PowerShell ISE", f5.clone()),
        ("code.exe", "main.py - Visual Studio Code", f5.clone()),
        ("pythonw.exe", "a.py - C:/a.py (3.13.0)", f5.clone()),
        (
            "excel.exe",
            "Microsoft Visual Basic for Applications",
            f5.clone(),
        ),
        ("pycharm64.exe", "app - main.py", key(&shift, Key::F(10))),
        (
            "code.exe",
            "study.ipynb - Visual Studio Code",
            key(&shift, Key::Enter),
        ),
        (
            "chrome.exe",
            "Untitled - Jupyter Notebook",
            key(&ctrl, Key::Enter),
        ),
        ("pythonw.exe", "IDLE Shell 3.13.0", types("import os\n")),
    ] {
        assert_eq!(run(app, title, &a), RiskClass::Run, "{app}: {a}");
    }
    // Elsewhere F5 loads a page again, and Shift+F5 stops.
    assert_eq!(run("chrome.exe", "News", &f5), RiskClass::Safe);
    let stop = key(&shift, Key::F(5));
    assert_eq!(run("code.exe", "main.py", &stop), RiskClass::Safe);

    let mut code = Context::new("code.exe", "main.py - Visual Studio Code");
    code.focused = el("edit", "Type the name of a command to run.");
    assert_eq!(fresh(&types(">Tasks: Run Task\n"), &code), RiskClass::Run);
    let file = types(">Python: Run Python File\n");
    assert_eq!(fresh(&file, &code), RiskClass::Run);
    assert_eq!(fresh(&types(">Format Document\n"), &code), RiskClass::Safe);
}

#[test]
fn each_program_runs_code_at_keys_of_its_own() {
    use Modifier::{Alt, Ctrl, Shift};
    let py = "main.py - Visual Studio Code";
    for (app, title, a, class) in [
        ("heidisql.exe", "", key(&[], Key::F(9)), RiskClass::Run),
        ("ssms.exe", "", key(&[Ctrl], Key::Char('e')), RiskClass::Run),
        (
            "dbeaver.exe",
            "",
            key(&[Alt], Key::Char('x')),
            RiskClass::Run,
        ),
        (
            "rstudio.exe",
            "Source editor",
            key(&[Shift, Ctrl], Key::Char('s')),
            RiskClass::Run,
        ),
        ("code.exe", py, key(&[Shift], Key::Enter), RiskClass::Run),
        ("code.exe", py, key(&[Ctrl], Key::Enter), RiskClass::Safe),
        (
            "notepad++.exe",
            "a.txt - Notepad++",
            key(&[Shift], Key::Enter),
            RiskClass::Safe,
        ),
        (
            "winword.exe",
            "Jupyter notes.docx - Word",
            key(&[Ctrl], Key::Enter),
            RiskClass::Safe,
        ),
        ("rgui.exe", "R Console", types("q()\n"), RiskClass::Run),
        (
            "rgui.exe",
            "RGui - [Untitled - R Editor]",
            types("x <- 1\n"),
            RiskClass::Safe,
        ),
    ] {
        assert_eq!(fresh(&a, &Context::new(app, title)), class, "{app}: {a}");
    }
    let mut matlab = Context::new("matlab.exe", "MATLAB R2026a");
    assert_eq!(fresh(&types("exit\n"), &matlab), RiskClass::Run);
    matlab.focused = el("edit", "Editor - C:/work/plot.m");
    assert_eq!(fresh(&types("x = 1\n"), &matlab), RiskClass::Safe);
}

#[test]
fn a_command_of_an_editor_asks_unless_it_is_known_to_run_nothing() {
    let mut code = Context::new("code.exe", "notes.md - Visual Studio Code");
    let enter = key(&[], Key::Enter);
    let holding = |name: &str, value: &str| {
        let mut e = el("edit", name).unwrap();
        e.value = Some(value.into());
        Some(e)
    };
    let commands = "Type the name of a command to run.";
    let files = "Search files by name (append : to go to line or @ to go to symbol)";
    for (name, value, class) in [
        (commands, ">rrpf", RiskClass::Run),
        (commands, ">Python: Clear Cache", RiskClass::Run),
        (commands, ">format document", RiskClass::Safe),
        (commands, ">View: Toggle Terminal", RiskClass::Safe),
        (files, ">rrpf", RiskClass::Run),
        (files, "task build", RiskClass::Run),
        (files, "debug server", RiskClass::Run),
        (files, "main.rs", RiskClass::Safe),
        // A quote in a letter, and a line of a list.
        (
            "notes.md, Editor Group 1",
            "> run the build",
            RiskClass::Safe,
        ),
        ("notes.md, Editor Group 1", "task list", RiskClass::Safe),
    ] {
        code.focused = holding(name, value);
        assert_eq!(fresh(&enter, &code), class, "{name}: {value}");
    }
    // The box shows ">" when the letters go in.
    code.focused = holding(commands, ">");
    let mut g = Gate::new();
    asks(
        &mut g,
        &key(&[Modifier::Ctrl, Modifier::Shift], Key::Char('p')),
        &code,
    );
    assert_eq!(
        asks(&mut g, &types("format document\n"), &code),
        RiskClass::Safe
    );
    assert_eq!(asks(&mut g, &types("rrpf\n"), &code), RiskClass::Run);

    let left = click(MouseButton::Left);
    for (row, class) in [
        ("Python: Run Python File in Terminal", RiskClass::Run),
        ("Format Document, Shift+Alt+F", RiskClass::Safe),
    ] {
        code.element = el("listitem", row);
        assert_eq!(fresh(&left, &code), class, "{row}");
    }
    // The editor may say that the row has the keyboard.
    for (row, class) in [
        ("Python: Run Python File in Terminal", RiskClass::Run),
        ("Format Document, Shift+Alt+F", RiskClass::Safe),
        ("main.rs, src, file results", RiskClass::Safe),
    ] {
        let mut g = Gate::new();
        code.focused = holding("notes.md, Editor Group 1", "");
        asks(&mut g, &key(&[Modifier::Ctrl], Key::Char('p')), &code);
        asks(&mut g, &types("ru"), &code);
        code.focused = el("listitem", row);
        assert_eq!(asks(&mut g, &enter, &code), class, "{row}");
    }
    // A file in the side bar is only shown.
    code.focused = el("treeitem", "src");
    code.element = el("treeitem", "run.py");
    assert_eq!(fresh(&left, &code), RiskClass::Safe);
}

#[test]
fn select_all_in_a_terminal_keeps_the_line() {
    let shell = Context::new("windowsterminal.exe", "PowerShell");
    let mut g = Gate::new();
    asks(&mut g, &types("format c:"), &shell);
    asks(&mut g, &key(&[Modifier::Ctrl], Key::Char('a')), &shell);
    asks(&mut g, &types("cmd /c "), &shell);
    let Decision::Hold(req) = g.authorize(&key(&[], Key::Enter), &shell) else {
        panic!("a terminal asks");
    };
    assert!(req.question.contains("format c:"), "{}", req.question);
}

#[test]
fn writing_about_passwords_is_not_typing_one() {
    for (role, name, secret) in [
        ("edit", "Security code", true),
        ("edit", "Password for example.com", true),
        ("edit", "PIN", true),
        ("document", "How we store a password - Google Docs", false),
        ("edit", "token.rs, Editor Group 1", false),
        ("edit", "password.ts", false),
    ] {
        assert_eq!(el(role, name).unwrap().is_secret(), secret, "{name}");
    }
}

#[test]
fn a_letter_on_a_web_page_is_a_shortcut_of_the_page() {
    let mut video = Context::new("chrome.exe", "A film - YouTube - Google Chrome");
    video.focused = el("button", "Play (k)");
    for k in ['j', 't', 'k'] {
        assert_eq!(fresh(&key(&[], Key::Char(k)), &video), RiskClass::Safe);
    }
    // On a button that asks, it may be the answer.
    video.focused = el("button", "Yes");
    video.around = "Delete this playlist?".into();
    let yes = key(&[], Key::Char('y'));
    assert_eq!(fresh(&yes, &video), RiskClass::Delete);
}

#[test]
fn opening_an_uninstaller_asks_wherever_the_word_stands() {
    let here = Context::new("explorer.exe", "Program Manager");
    for (app, class) in [
        ("Uninstall Spotify", RiskClass::Delete),
        ("Spotify uninstall", RiskClass::Delete),
        ("Spotify", RiskClass::Safe),
    ] {
        assert_eq!(fresh(&Action::Open(app.into()), &here), class, "{app}");
    }
}

#[test]
fn a_letter_in_the_menu_of_a_file_asks() {
    let mut menu = Context::new("explorer.exe", "Downloads - File Explorer");
    menu.focused = el("menuitem", "Open");
    assert_eq!(fresh(&key(&[], Key::Char('d')), &menu), RiskClass::Run);
    assert_eq!(fresh(&types("d"), &menu), RiskClass::Run);
    // Among the files it goes to a name.
    menu.focused = el("listitem", "notes.txt");
    assert_eq!(fresh(&key(&[], Key::Char('d')), &menu), RiskClass::Safe);
}

#[test]
fn a_script_is_a_command_however_the_address_bar_is_sent_off() {
    let script = "javascript:document.forms[0].submit()";
    let bar = |in_page| {
        Some(Element {
            in_page,
            value: Some(script.into()),
            ..el("edit", "Address and search bar").unwrap()
        })
    };
    let mut page = Context::new("chrome.exe", "Shop - Google Chrome");
    let vault = "https://vault.bitwarden.com/#/vault";
    for url in [
        "https://mail.google.com/mail/u/0/",
        "https://shop.example/",
        vault,
    ] {
        page.page = Some(url.into());
        page.focused = bar(false);
        let sends_off = |a: &Action, page: &Context| {
            let mut g = Gate::new();
            let _ = g.authorize(&types(script), page);
            match g.authorize(a, page) {
                Decision::Go(_) => panic!("{url}: {a} goes"),
                Decision::Hold(req) => assert!(url != vault && req.class == RiskClass::Run),
                Decision::Refuse(_) => assert_eq!(url, vault),
            }
        };
        for with in [Modifier::Ctrl, Modifier::Alt, Modifier::Shift] {
            sends_off(&key(&[with], Key::Enter), &page);
        }
        for (role, name) in [("listitem", script), ("button", "Go to the address")] {
            page.element = Some(Element {
                in_page: false,
                ..el(role, name).unwrap()
            });
            sends_off(&click(MouseButton::Left), &page);
        }
    }
    // A bar the tree lists without its page.
    page.page = None;
    page.focused = bar(true);
    let go = types(&format!("{script}\n"));
    assert_eq!(fresh(&go, &page), RiskClass::Run);
}

#[test]
fn a_search_with_a_colon_in_it_is_a_search() {
    let mut page = Context::new("chrome.exe", "News - Google Chrome");
    page.focused = Some(Element {
        in_page: false,
        ..el("edit", "Address and search bar").unwrap()
    });
    for text in [
        "css cursor: pointer\n",
        "premier league scores: today\n",
        "research: ai agents\n",
        "https://en.wikipedia.org/wiki/Features:_a\n",
    ] {
        let mut g = Gate::new();
        asks(&mut g, &key(&[Modifier::Ctrl], Key::Char('l')), &page);
        assert_eq!(asks(&mut g, &types(text), &page), RiskClass::Safe, "{text}");
    }
    page.element = el("link", "JavaScript: the good parts");
    assert_eq!(fresh(&click(MouseButton::Left), &page), RiskClass::Safe);
}

#[test]
fn letters_and_enter_open_what_they_pick() {
    let mut folder = Context::new("explorer.exe", "Downloads - File Explorer");
    folder.focused = el("listitem", "notes.txt");
    assert_eq!(fresh(&types("setup\n"), &folder), RiskClass::Run);
    assert_eq!(fresh(&key(&[], Key::Enter), &folder), RiskClass::Safe);
    // The focus reads as the list itself, or as nothing.
    for focus in [el("list", "Items View"), None] {
        let mut g = Gate::new();
        folder.focused = focus.clone();
        folder.element = el("listitem", "setup.exe");
        asks(&mut g, &click(MouseButton::Left), &folder);
        folder.element = None;
        let enter = key(&[], Key::Enter);
        assert_eq!(asks(&mut g, &enter, &folder), RiskClass::Run, "{focus:?}");
    }
}

#[test]
fn a_letter_after_a_right_click_picks_from_the_menu() {
    let mut folder = Context::new("explorer.exe", "Downloads - File Explorer");
    folder.element = el("listitem", "setup.exe");
    folder.focused = el("listitem", "setup.exe");
    let mut g = Gate::new();
    asks(&mut g, &click(MouseButton::Right), &folder);
    folder.element = None;
    let letter = key(&[], Key::Char('o'));
    assert_eq!(asks(&mut g, &letter, &folder), RiskClass::Run);
    assert_eq!(asks(&mut g, &letter, &folder), RiskClass::Safe);
    asks(&mut g, &click(MouseButton::Right), &folder);
    asks(&mut g, &key(&[], Key::Esc), &folder);
    assert_eq!(asks(&mut g, &letter, &folder), RiskClass::Safe);
}

#[test]
fn typing_at_a_file_and_a_still_drag_are_clicks_too() {
    let at = Target::Pixel(Point::new(300, 110));
    let click = Action::Click {
        target: at,
        button: MouseButton::Left,
        count: 1,
    };
    let fill = Action::Type {
        target: Some(at),
        text: String::new(),
    };
    let still = Action::Drag { from: at, to: at };
    let mut folder = Context::new("explorer.exe", "Downloads - File Explorer");
    folder.element = el("listitem", "setup.exe");
    for a in [&click, &fill, &still] {
        for b in [&click, &fill, &still] {
            let mut g = Gate::new();
            assert_eq!(asks(&mut g, a, &folder), RiskClass::Safe, "{a}");
            assert_eq!(asks(&mut g, b, &folder), RiskClass::Run, "{a}, {b}");
        }
        // Where one click opens a file.
        folder.again = true;
        assert_eq!(fresh(a, &folder), RiskClass::Run, "{a}");
        folder.again = false;
    }
}

#[test]
fn marking_text_and_framing_files_press_nothing() {
    let px = |x| Target::Pixel(Point::new(x, 200));
    let drag = Action::Drag {
        from: px(100),
        to: px(400),
    };
    let mut page = Context::new("chrome.exe", "News - Google Chrome");
    page.dragged = el("text", "A story");
    page.element = el("link", "Install Python on Windows");
    assert_eq!(fresh(&drag, &page), RiskClass::Safe);
    // Down and up on one button is a click.
    page.dragged = page.element.clone();
    assert_eq!(fresh(&drag, &page), RiskClass::Run);

    let mut folder = Context::new("explorer.exe", "Downloads - File Explorer");
    folder.element = el("listitem", "setup.exe");
    folder.dragged = el("list", "Items View");
    let mut g = Gate::new();
    assert_eq!(asks(&mut g, &drag, &folder), RiskClass::Safe);
    // One of the framed files may be a program; one that was moved is what it is.
    let enter = key(&[], Key::Enter);
    let mut then = Context::new("explorer.exe", "Downloads - File Explorer");
    then.focused = el("listitem", "notes.txt");
    assert_eq!(asks(&mut g, &enter, &then), RiskClass::Run);
    folder.dragged = el("listitem", "notes.txt");
    folder.element = el("listitem", "Invoices");
    let mut g = Gate::new();
    assert_eq!(asks(&mut g, &drag, &folder), RiskClass::Safe);
    assert_eq!(asks(&mut g, &enter, &then), RiskClass::Safe);
}
