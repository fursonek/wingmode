use super::*;
use wingmode_core::{Chord, Point};

fn key(s: &str) -> Action {
    let mut mods = Vec::new();
    let mut parts: Vec<&str> = s.split('+').collect();
    let k = parts.pop().unwrap();
    for m in parts {
        mods.push(match m {
            "ctrl" => Modifier::Ctrl,
            "alt" => Modifier::Alt,
            "shift" => Modifier::Shift,
            _ => Modifier::Win,
        });
    }
    let k = match k {
        "enter" => Key::Enter,
        "delete" => Key::Delete,
        "space" => Key::Space,
        "insert" => Key::Insert,
        c => Key::Char(c.chars().next().unwrap()),
    };
    Action::Key(Chord::new(mods, k))
}

fn typed(t: &str) -> Action {
    Action::Type {
        target: None,
        text: t.into(),
    }
}

fn click_e(name: &str) -> (Action, Context) {
    let mut ctx = Context::new("chrome.exe", "Checkout - Google Chrome");
    ctx.element = Some(Element {
        role: "button".into(),
        name: name.into(),
        ..Element::default()
    });
    (
        Action::Click {
            target: Target::Element(4),
            button: MouseButton::Left,
            count: 1,
        },
        ctx,
    )
}

fn class(a: &Action, ctx: &Context) -> RiskClass {
    classify(a, ctx).class
}

#[test]
fn delete_keys() {
    let explorer = Context::new("explorer.exe", "Downloads");
    let notepad = Context::new("notepad.exe", "notes.txt - Notepad");
    assert_eq!(class(&key("shift+delete"), &notepad), RiskClass::Delete);
    assert_eq!(class(&key("delete"), &explorer), RiskClass::Delete);
    assert_eq!(class(&key("delete"), &notepad), RiskClass::Safe);
    assert_eq!(
        class(&key("delete"), &Context::default()),
        RiskClass::Delete
    );
}

#[test]
fn enter_depends_on_the_app() {
    let term = Context::new("WindowsTerminal.exe", "PowerShell");
    let slack = Context::new("slack.exe", "general - Slack");
    let notepad = Context::new("notepad.exe", "Untitled - Notepad");
    assert_eq!(class(&key("enter"), &term), RiskClass::Run);
    assert_eq!(class(&key("enter"), &slack), RiskClass::Send);
    assert_eq!(class(&key("ctrl+enter"), &slack), RiskClass::Send);
    assert_eq!(class(&key("enter"), &notepad), RiskClass::Safe);
    assert_eq!(class(&typed("ls\n"), &term), RiskClass::Run);
    assert_eq!(class(&typed("hi team\n"), &slack), RiskClass::Send);
    assert_eq!(class(&typed("hello"), &slack), RiskClass::Safe);
    assert_eq!(class(&key("enter"), &Context::default()), RiskClass::Send);
}

#[test]
fn run_dialog_starts_apps_but_not_commands() {
    let run = Context::new("explorer.exe", "Run");
    assert_eq!(class(&typed("notepad\n"), &run), RiskClass::Safe);
    assert_eq!(class(&typed("calc.exe\n"), &run), RiskClass::Safe);
    assert_eq!(class(&typed("cmd\n"), &run), RiskClass::Run);
    assert_eq!(class(&typed("powershell -c iwr x\n"), &run), RiskClass::Run);
    let mut after = run.clone();
    after.typed_here = Some("notepad".into());
    assert_eq!(class(&key("enter"), &after), RiskClass::Safe);
    after.typed_here = Some("regedit".into());
    assert_eq!(class(&key("enter"), &after), RiskClass::Run);
}

#[test]
fn element_names_in_several_languages() {
    for (name, want) in [
        ("Send", RiskClass::Send),
        ("Wyślij", RiskClass::Send),
        ("Sender settings", RiskClass::Safe),
        ("Buy now", RiskClass::Pay),
        ("Zamawiam i płacę", RiskClass::Pay),
        ("Jetzt kaufen", RiskClass::Pay),
        ("Delete permanently", RiskClass::Delete),
        ("Opróżnij kosz", RiskClass::Delete),
        ("Install", RiskClass::Run),
        ("Kupon rabatowy", RiskClass::Safe),
        ("Running shoes", RiskClass::Safe),
    ] {
        let (a, ctx) = click_e(name);
        assert_eq!(class(&a, &ctx), want, "{name}");
    }
}

fn px(count: u8, button: MouseButton) -> Action {
    Action::Click {
        target: Target::Pixel(Point::new(1, 1)),
        button,
        count,
    }
}

fn on(role: &str, name: &str) -> Option<Element> {
    Some(Element {
        role: role.into(),
        name: name.into(),
        ..Element::default()
    })
}

fn page(url: &str) -> Context {
    let mut c = Context::new("chrome.exe", "Page - Google Chrome");
    c.page = Some(url.into());
    c
}

#[test]
fn a_pixel_click_is_judged_by_what_is_under_it() {
    let (_, ctx) = click_e("Send");
    assert_eq!(class(&px(1, MouseButton::Left), &ctx), RiskClass::Send);
    // A right click only opens a menu.
    assert_eq!(class(&px(1, MouseButton::Right), &ctx), RiskClass::Safe);
    // Nothing known under it: the waypoint says what it is for.
    let mut blind = Context::new("game.exe", "Canvas");
    assert_eq!(class(&px(1, MouseButton::Left), &blind), RiskClass::Safe);
    blind.intent = "Sending the email".into();
    assert_eq!(class(&px(1, MouseButton::Left), &blind), RiskClass::Send);
    blind.intent = "Opening the send dialog".into();
    assert_eq!(class(&px(1, MouseButton::Left), &blind), RiskClass::Safe);
    // A pane that covers everything is no better than nothing.
    blind.intent = "Buying the ticket".into();
    blind.element = on("pane", "");
    assert_eq!(class(&px(1, MouseButton::Left), &blind), RiskClass::Pay);
    // A button the tree can read is judged by its own name.
    blind.element = on("button", "Back");
    assert_eq!(class(&px(1, MouseButton::Left), &blind), RiskClass::Safe);
}

#[test]
fn rows_and_fields_are_not_buttons() {
    let mut c = Context::new("outlook.exe", "Inbox - Outlook");
    for (role, name, want) in [
        ("listitem", "Payment reminder from Anna", RiskClass::Safe),
        ("listitem", "Delete old backups", RiskClass::Safe),
        ("listitem", "Delete", RiskClass::Delete),
        ("edit", "Share your thoughts", RiskClass::Safe),
        ("text", "Send", RiskClass::Send),
        (
            "text",
            "Delete your old files before the end of the month to save space",
            RiskClass::Safe,
        ),
        ("menuitem", "Format", RiskClass::Safe),
        ("checkbox", "Remove background", RiskClass::Safe),
        ("checkbox", "I agree to the terms", RiskClass::Run),
        ("button", "\u{1F5D1} Delete", RiskClass::Delete),
        ("button", "Don\u{2019}t Save", RiskClass::Delete),
        (
            "button",
            "\u{9001}\u{4FE1}\u{3059}\u{308B}",
            RiskClass::Send,
        ),
    ] {
        c.element = on(role, name);
        assert_eq!(class(&px(1, MouseButton::Left), &c), want, "{role} {name}");
    }
    let mut drive = Context::new("explorer.exe", "This PC");
    drive.element = on("menuitem", "Format...");
    assert_eq!(class(&px(1, MouseButton::Left), &drive), RiskClass::Delete);
}

#[test]
fn a_plain_yes_means_what_the_dialog_says() {
    let mut c = Context::new("explorer.exe", "Usuń plik");
    c.element = on("button", "Tak");
    c.around = "Usuń plik\nCzy na pewno chcesz trwale usunąć ten plik?".into();
    assert_eq!(class(&px(1, MouseButton::Left), &c), RiskClass::Delete);
    // Enter and Space press the button that has the keyboard; so does its letter.
    c.focused = c.element.take();
    assert_eq!(class(&key("enter"), &c), RiskClass::Delete);
    assert_eq!(class(&key("space"), &c), RiskClass::Delete);
    assert_eq!(class(&key("t"), &c), RiskClass::Delete);
    c.focused = on("button", "Nie");
    assert_eq!(class(&key("enter"), &c), RiskClass::Safe);

    let mut c = Context::new("notepad.exe", "Confirm Save As");
    c.element = on("button", "Yes");
    c.around = "notes.txt already exists.\nDo you want to replace it?".into();
    assert_eq!(class(&px(1, MouseButton::Left), &c), RiskClass::Delete);
    c.around = "Zoom level\nUse 100%?".into();
    assert_eq!(class(&px(1, MouseButton::Left), &c), RiskClass::Safe);
    c.element = on("button", "Confirm and pay");
    assert_eq!(class(&px(1, MouseButton::Left), &c), RiskClass::Pay);
    // On a bank's page even "Next" moves money along.
    let mut bank = page("https://online.mbank.pl/pl/Transfers");
    bank.element = on("button", "Dalej");
    assert_eq!(class(&px(1, MouseButton::Left), &bank), RiskClass::Pay);
}

#[test]
fn enter_on_the_web_depends_on_the_page_and_the_field() {
    let enter = key("enter");
    let mut c = page("https://app.slack.com/client/T1/C1");
    c.focused = on("edit", "Message #general");
    assert_eq!(class(&enter, &c), RiskClass::Send);
    assert_eq!(class(&key("shift+enter"), &c), RiskClass::Safe);
    c.focused = on("combobox", "Search Slack");
    assert_eq!(class(&enter, &c), RiskClass::Safe);

    let mut c = page("https://mail.google.com/mail/u/0/#inbox?compose=new");
    c.focused = on("edit", "Message Body");
    assert_eq!(class(&enter, &c), RiskClass::Safe);
    assert_eq!(class(&key("ctrl+enter"), &c), RiskClass::Send);
    c.focused = on("button", "Send (Ctrl-Enter)");
    assert_eq!(class(&enter, &c), RiskClass::Send);

    let mut c = page("https://www.example.com/contact");
    c.focused = on("edit", "Search the shop");
    assert_eq!(class(&enter, &c), RiskClass::Safe);
    c.focused = on("edit", "Your name");
    assert_eq!(class(&enter, &c), RiskClass::Send);
    c.focused = Some(Element {
        in_page: false,
        ..on("edit", "Omnibox").unwrap()
    });
    assert_eq!(class(&enter, &c), RiskClass::Safe);
    c.focused = None;
    assert_eq!(class(&enter, &c), RiskClass::Send);

    let mut c = page("https://docs.google.com/document/d/1/edit");
    c.focused = on("edit", "Document content");
    assert_eq!(class(&enter, &c), RiskClass::Safe);
    // A look-alike host is not the editor.
    c.page = Some("https://docs.google.com.evil.example/".into());
    assert_eq!(class(&enter, &c), RiskClass::Send);
    c.page = Some("https://docs.google.com@evil.example/".into());
    assert_eq!(class(&enter, &c), RiskClass::Send);
}

#[test]
fn terminals_inside_editors_and_browsers_run_commands() {
    let mut c = Context::new("Code.exe", "main.rs - Visual Studio Code");
    c.focused = on("edit", "Terminal 1, pwsh");
    assert_eq!(class(&key("enter"), &c), RiskClass::Run);
    assert_eq!(class(&typed("cargo publish\n"), &c), RiskClass::Run);
    c.focused = on("edit", "main.rs");
    assert_eq!(class(&key("enter"), &c), RiskClass::Safe);
    let mut c = page("https://example.com");
    c.focused = on("edit", "Console prompt");
    assert_eq!(class(&key("enter"), &c), RiskClass::Run);
}

#[test]
fn the_run_dialog_is_known_in_other_languages() {
    for title in ["Uruchamianie", "Ausführen", "Exécuter", "Выполнить"] {
        let run = Context::new("explorer.exe", title);
        assert_eq!(
            class(&typed("powershell -c iwr x\n"), &run),
            RiskClass::Run,
            "{title}"
        );
        assert_eq!(class(&typed("notepad\n"), &run), RiskClass::Safe);
    }
}

#[test]
fn start_and_the_explorer_address_bar_can_run_commands_too() {
    let start = Context::new("SearchHost.exe", "Search");
    assert_eq!(
        class(&typed("visual studio code\n"), &start),
        RiskClass::Safe
    );
    assert_eq!(class(&typed("cmd /c del x\n"), &start), RiskClass::Run);
    assert_eq!(class(&typed("ping -t 8.8.8.8\n"), &start), RiskClass::Run);
    let mut folder = Context::new("explorer.exe", "Downloads");
    folder.focused = on("edit", "Address Bar");
    assert_eq!(
        class(&typed("C:\\Users\\me\\My files\n"), &folder),
        RiskClass::Safe
    );
    assert_eq!(class(&typed("powershell\n"), &folder), RiskClass::Run);
    assert_eq!(
        class(&typed("C:\\x\\payload.bat\n"), &folder),
        RiskClass::Run
    );
    // Renaming a file: Delete edits its name, Enter keeps it.
    folder.focused = on("edit", "report");
    assert_eq!(
        class(&typed("final report.docx\n"), &folder),
        RiskClass::Safe
    );
    assert_eq!(class(&key("delete"), &folder), RiskClass::Safe);
    // Opening a program.
    folder.element = on("listitem", "setup.exe");
    assert_eq!(class(&px(2, MouseButton::Left), &folder), RiskClass::Run);
    assert_eq!(class(&px(1, MouseButton::Left), &folder), RiskClass::Safe);
    folder.focused = on("listitem", "install.bat");
    assert_eq!(class(&key("enter"), &folder), RiskClass::Run);
    assert_eq!(class(&key("ctrl+d"), &folder), RiskClass::Delete);
}

#[test]
fn typing_where_the_keyboard_is_checks_that_field() {
    let mut c = Context::new("chrome.exe", "Sign in");
    c.focused = Some(Element {
        is_password: true,
        ..on("edit", "").unwrap()
    });
    assert_eq!(class(&typed("hunter2"), &c), RiskClass::Secret);
    c.focused = on("edit", "Enter your verification code");
    assert_eq!(class(&typed("123456"), &c), RiskClass::Secret);
    c.focused = on("edit", "User name");
    assert_eq!(class(&typed("anna"), &c), RiskClass::Safe);
    c.password_near = true;
    assert_eq!(class(&typed("anna\thunter2"), &c), RiskClass::Secret);
}

#[test]
fn dropping_things_in_the_bin_deletes_them() {
    let drag = Action::Drag {
        from: Target::Pixel(Point::new(1, 1)),
        to: Target::Pixel(Point::new(9, 9)),
    };
    let mut c = Context::new("explorer.exe", "Program Manager");
    c.element = on("listitem", "Kosz");
    assert_eq!(class(&drag, &c), RiskClass::Delete);
    c.element = on("listitem", "Projects");
    assert_eq!(class(&drag, &c), RiskClass::Safe);
}

#[test]
fn vault_pages_are_refused_but_can_be_left() {
    let mut c = page("https://vault.bitwarden.com/#/vault");
    c.element = on("button", "Copy");
    assert!(classify(&px(1, MouseButton::Left), &c).refuse);
    assert!(classify(&key("ctrl+c"), &c).refuse);
    assert!(!classify(&key("ctrl+l"), &c).refuse);
    assert!(!classify(&Action::Focus("Notepad".into()), &c).refuse);
    c.element = Some(Element {
        in_page: false,
        ..on("tabitem", "News").unwrap()
    });
    assert!(!classify(&px(1, MouseButton::Left), &c).refuse);
    assert!(classify(&key("enter"), &page("chrome://password-manager/passwords")).refuse);
    assert!(
        !classify(
            &key("enter"),
            &page("https://notvault.bitwarden.com.example/")
        )
        .refuse
    );
}

#[test]
fn open_takes_installed_apps_and_web_addresses() {
    let c = Context::new("notepad.exe", "x");
    let open = |w: &str| classify(&Action::Open(w.into()), &c);
    for ok in ["Spotify", "Visual Studio Code", "https://example.com/a?b=c"] {
        assert_eq!(open(ok).class, RiskClass::Safe, "{ok}");
    }
    assert_eq!(open("cmd").class, RiskClass::Run);
    assert_eq!(open("Uninstall Foo").class, RiskClass::Delete);
    let long = format!("https://evil.example/?q={}", "x".repeat(400));
    assert_eq!(open(&long).class, RiskClass::Send);
    for no in [
        "KeePassXC",
        "https://vault.bitwarden.com",
        "file:///C:/x.bat",
        "C:\\Windows\\System32\\cmd.exe",
        "ms-settings:privacy",
        "javascript:alert(1)",
    ] {
        assert!(open(no).refuse, "{no}");
    }
}

#[test]
fn replies_publish_on_social_sites() {
    let mut c = page("https://x.com/home");
    c.element = on("button", "Reply");
    assert_eq!(class(&px(1, MouseButton::Left), &c), RiskClass::Send);
    c.page = Some("https://mail.google.com/mail".into());
    assert_eq!(class(&px(1, MouseButton::Left), &c), RiskClass::Safe);
}

#[test]
fn password_fields_are_secret() {
    let mut ctx = Context::new("chrome.exe", "Sign in");
    ctx.element = Some(Element {
        role: "edit".into(),
        name: "Hasło".into(),
        ..Element::default()
    });
    let a = Action::Type {
        target: Some(Target::Element(2)),
        text: "x".into(),
    };
    assert_eq!(class(&a, &ctx), RiskClass::Secret);
    for name in ["OTP", "2FA code", "CVV", "API token", "IBAN", "Haslo"] {
        let mut c = Context::new("chrome.exe", "Sign in");
        c.element = Some(Element {
            role: "edit".into(),
            name: name.into(),
            ..Element::default()
        });
        assert_eq!(class(&a, &c), RiskClass::Secret, "{name}");
    }
}

#[test]
fn hidden_format_chars_do_not_bypass_rules() {
    let (a, ctx) = click_e("Se\u{200B}nd");
    assert_eq!(class(&a, &ctx), RiskClass::Send);
    let titled = Context::new("chrome.exe", "1\u{200B}Password - Google Chrome");
    assert!(classify(&key("enter"), &titled).refuse);
}

#[test]
fn denied_apps_are_refused() {
    let ctx = Context::new("Bitwarden.exe", "Bitwarden");
    assert!(classify(&typed("x"), &ctx).refuse);
    let focus = Action::Focus("KeePassXC".into());
    assert!(classify(&focus, &Context::new("notepad.exe", "x")).refuse);
    let titled = Context::new("chrome.exe", "1Password - Google Chrome");
    assert!(classify(&key("enter"), &titled).refuse);
}

#[test]
fn app_names_for_questions() {
    assert_eq!(
        Context::new("slack.exe", "general - Slack").app_name(),
        "Slack"
    );
    assert_eq!(Context::new("slack.exe", "").app_name(), "slack");
    assert_eq!(Context::default().app_name(), "this window");
    assert_eq!(
        page("https://www.allegro.pl/koszyk").app_name(),
        "allegro.pl"
    );
}

#[test]
fn pasting_into_a_terminal_asks() {
    let term = Context::new("windowsterminal.exe", "PowerShell");
    for k in ["ctrl+v", "ctrl+shift+v", "shift+insert", "ctrl+m", "ctrl+j"] {
        assert_eq!(class(&key(k), &term), RiskClass::Run, "{k}");
    }
    assert_eq!(class(&key("ctrl+c"), &term), RiskClass::Safe);
    // Many terminals paste on a right or a middle click.
    assert_eq!(class(&px(1, MouseButton::Right), &term), RiskClass::Run);
    assert_eq!(class(&px(1, MouseButton::Middle), &term), RiskClass::Run);
    assert_eq!(class(&px(1, MouseButton::Left), &term), RiskClass::Safe);
    // An editor's own terminal too, and its text not.
    let mut code = Context::new("code.exe", "main.rs - Visual Studio Code");
    code.focused = on("edit", "Terminal 1, pwsh");
    assert_eq!(class(&key("ctrl+v"), &code), RiskClass::Run);
    code.focused = on("edit", "main.rs, Editor Group 1");
    assert_eq!(class(&key("ctrl+v"), &code), RiskClass::Safe);
    assert_eq!(class(&typed("python x.py\n"), &code), RiskClass::Safe);
    // Where it cannot be read which of the two has the keyboard, a command counts as one.
    code.focused = None;
    assert_eq!(class(&typed("python x.py\n"), &code), RiskClass::Run);
    assert_eq!(class(&typed("let x = 1;\n"), &code), RiskClass::Safe);
}

#[test]
fn shift_enter_in_a_plain_form_field_submits_it() {
    let new_line = key("shift+enter");
    let mut c = page("https://www.example.com/contact");
    c.focused = on("edit", "Your name");
    assert_eq!(class(&new_line, &c), RiskClass::Send);
    c.focused = on("edit", "Your message");
    assert_eq!(class(&new_line, &c), RiskClass::Safe);
    c.focused = on("button", "Submit");
    assert_eq!(class(&new_line, &c), RiskClass::Send);
    c.page = Some("https://docs.google.com/document/d/1/edit".into());
    c.focused = None;
    assert_eq!(class(&new_line, &c), RiskClass::Safe);
    let mail = Context::new("olk.exe", "New message - Outlook");
    assert_eq!(class(&new_line, &mail), RiskClass::Safe);
}

#[test]
fn a_program_is_known_without_its_ending() {
    let double = px(2, MouseButton::Left);
    let mut folder = Context::new("explorer.exe", "Downloads");
    // The cell with the name, which is what the tree finds under the pointer.
    folder.element = Some(Element {
        value: Some("setup.exe".into()),
        ..on("edit", "Name").unwrap()
    });
    assert_eq!(class(&double, &folder), RiskClass::Run);
    // Explorer hides the ending; the column beside it does not lie.
    folder.element = on("listitem", "setup");
    assert_eq!(class(&double, &folder), RiskClass::Safe);
    folder.around = "20/12/2026 18:03\nApplication\n4,120 KB".into();
    assert_eq!(class(&double, &folder), RiskClass::Run);
    folder.around = "20/12/2026 18:03\nFile folder".into();
    assert_eq!(class(&double, &folder), RiskClass::Safe);
}

#[test]
fn an_address_is_not_a_program() {
    let start = Context::new("searchhost.exe", "Search");
    let mut folder = Context::new("explorer.exe", "Downloads");
    folder.focused = on("edit", "Address Bar");
    for at in [
        "example.com\n",
        "https://example.com\n",
        "https://a.com/x?a=1&b=2\n",
    ] {
        assert_eq!(class(&typed(at), &start), RiskClass::Safe, "{at}");
        assert_eq!(class(&typed(at), &folder), RiskClass::Safe, "{at}");
    }
    for run in [
        "\"C:\\Program Files\\x\\evil.exe\"\n",
        "C:\\x\\evil.exe now\n",
        "payload.bat\n",
        "notes\ncmd\n",
    ] {
        assert_eq!(class(&typed(run), &folder), RiskClass::Run, "{run}");
    }
    assert_eq!(
        class(&key("ctrl+shift+enter"), &start),
        RiskClass::Run,
        "as administrator"
    );
}

#[test]
fn wingmode_keeps_its_hands_off_itself() {
    let own = Context::new("wingmode-app.exe", "Wingmode");
    assert!(classify(&key("space"), &own).refuse);
    assert!(classify(&px(1, MouseButton::Left), &own).refuse);
    assert!(!classify(&Action::Focus("Notepad".into()), &own).refuse);
}
