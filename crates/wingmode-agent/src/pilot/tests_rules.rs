//! The rules in a desktop of several windows: they are about the window an action really goes
//! to, whatever the model was shown and however the text got there.

use std::sync::atomic::{AtomicBool, Ordering};

use wingmode_core::{PlanReply, PlanRequest, Rect, UiElement, WindowInfo};

use super::hands::Hands;
use super::tests_world::*;
use super::*;

const LEFT: Rect = Rect::new(0, 0, 400, 600);
const RIGHT: Rect = Rect::new(400, 0, 400, 600);

fn window(app: &str, title: &str, bounds: Rect, handle: isize) -> WindowInfo {
    WindowInfo {
        app: app.into(),
        title: title.into(),
        front: handle == 1,
        bounds,
        handle,
        ..WindowInfo::default()
    }
}

/// Notepad in front on the left, and `app` beside it on the right.
fn beside(app: &str, title: &str) -> Desk {
    Desk::new("notepad.exe", "Notes - Notepad").with(|w| {
        w.snap.window = LEFT;
        w.windows = vec![
            window("notepad.exe", "Notes - Notepad", LEFT, 1),
            window(app, title, RIGHT, 2),
        ];
    })
}

fn staying_out_of(names: &[&str]) -> FlightOptions {
    FlightOptions {
        policy: Policy {
            deny: names.iter().map(ToString::to_string).collect(),
            ..Policy::default()
        },
        ..opts()
    }
}

fn page(url: &str) -> UiElement {
    UiElement {
        bounds: Rect::new(0, 80, 800, 520),
        value: Some(url.into()),
        ..el("document", "Accounts")
    }
}

#[tokio::test]
async fn a_pixel_in_a_private_window_is_left_alone() {
    let desk = beside("signal.exe", "Anna");
    let model = Model::says(&["click @600,300", "click @200,300", "done"]);
    let mut who = Person::new(true);
    flight(&desk, &model, &mut who, &staying_out_of(&["signal"])).await;
    assert_eq!(desk.log(), ["click"], "only the one in Notepad");
    assert!(
        model.prompt(1).contains("stays out of it"),
        "{}",
        model.prompt(1)
    );
    assert!(!model.prompt(1).contains("Anna"));
}

#[tokio::test]
async fn a_flight_in_one_app_does_not_click_beside_it() {
    let desk = beside("calc.exe", "Calculator");
    let o = FlightOptions {
        policy: Policy {
            only: Some("notepad".into()),
            ..Policy::default()
        },
        ..opts()
    };
    let model = Model::says(&["click @600,300", "scroll @600,300 down 3", "done"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(desk.log().is_empty(), "{:?}", desk.log());
}

#[tokio::test]
async fn the_rules_are_those_of_the_window_under_the_pointer() {
    // In Notepad nothing pastes on a right click; in a terminal it does.
    let desk = beside("windowsterminal.exe", "PowerShell");
    let mut who = Person::new(false);
    let r = flight(
        &desk,
        &Model::says(&["click @600,300 right"]),
        &mut who,
        &opts(),
    )
    .await;
    assert_eq!(r.outcome, Outcome::Declined);
    assert!(who.asked[0].starts_with("run "), "{:?}", who.asked);

    // What an "OK" behind the window in front agrees to is not known.
    let desk = beside("setup.exe", "Setup").with(|w| w.under = Some(el("button", "OK")));
    let mut who = Person::new(false);
    flight(&desk, &Model::says(&["click @600,300"]), &mut who, &opts()).await;
    assert_eq!(who.asked.len(), 1, "{:?}", who.asked);
}

#[tokio::test]
async fn a_window_that_came_up_during_the_hold_is_not_clicked() {
    let desk = beside("shop.exe", "Shop").with(|w| w.under = Some(el("button", "Send")));
    let mut who = Person::new(true);
    let moved = desk.clone();
    who.on_ask = Some(Box::new(move || {
        moved.change(|w| w.windows[1].handle = 3);
    }));
    let model = Model::says(&["click @600,300", "done"]);
    flight(&desk, &model, &mut who, &opts()).await;
    assert_eq!(who.asked.len(), 1);
    assert!(desk.log().is_empty(), "{:?}", desk.log());
    assert!(model.prompt(1).contains("another window came up"));
}

#[tokio::test]
async fn a_control_under_another_window_is_not_clicked_through_it() {
    let desk = beside("player.exe", "Player").with(|w| {
        w.snap.elements = vec![UiElement {
            bounds: Rect::new(500, 100, 80, 30),
            ..el("button", "Bold")
        }];
    });
    let model = Model::says(&["click e1", "done"]);
    flight(&desk, &model, &mut Person::new(true), &opts()).await;
    assert!(desk.log().is_empty(), "{:?}", desk.log());
    assert!(
        model.prompt(1).contains("lies over it"),
        "{}",
        model.prompt(1)
    );
}

#[tokio::test]
async fn a_private_app_is_not_brought_forward_by_its_name() {
    let desk = beside("signal.exe", "Anna and Marek");
    let model = Model::says(&["focus \"signal\"", "done"]);
    let o = staying_out_of(&["Anna"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(desk.log().is_empty(), "{:?}", desk.log());
    let p = model.prompt(1);
    assert!(p.contains("focus \"signal\"  # not done"), "{p}");
    assert!(!p.contains("Marek"), "{p}");
}

#[tokio::test]
async fn a_listed_site_is_private_in_a_window_behind_too() {
    let title = "Your accounts - Google Chrome";
    let look = |desk: &Desk, o: &FlightOptions| {
        let (mut tree, mut input) = (desk.clone(), desk.clone());
        let mut who = Person::new(true);
        let mut c = cockpit::Cockpit::new(&mut tree, &mut input, &mut who, o);
        look::look(&mut c)
    };
    let o = staying_out_of(&["mybank.com"]);
    let desk = beside("chrome.exe", title)
        .with(|w| w.pages = vec![(2, "https://online.mybank.com/accounts")]);
    let view = look(&desk, &o);
    assert_eq!(view.masks, [RIGHT]);
    let model = Model::says(&["click @600,300", "focus \"accounts\"", "done"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(!model.prompt(0).contains("Your accounts"));
    assert!(desk.log().is_empty(), "{:?}", desk.log());

    // Another page is as open as ever, unless the listed one is beside it.
    let news = beside("chrome.exe", title).with(|w| w.pages = vec![(2, "https://news.com/")]);
    assert!(look(&news, &o).masks.is_empty());
    news.change(|w| w.pages.push((2, "https://online.mybank.com/")));
    assert_eq!(look(&news, &o).masks, [RIGHT]);

    // A minimized window shows nothing, and its title says nothing either.
    let small = beside("chrome.exe", title).with(|w| w.windows[1].minimized = true);
    let view = look(&small, &o);
    assert!(view.masks.is_empty());
    assert!(!view.windows[1].title.contains("accounts"));
    assert_eq!(look(&small, &opts()).windows[1].title, title);

    // A page nobody can name is not shown either, but it can be brought forward and read.
    let dumb = beside("chrome.exe", title);
    assert_eq!(look(&dumb, &o).masks, [RIGHT]);
    assert!(look(&dumb, &opts()).masks.is_empty(), "no sites are listed");
    let model = Model::says(&["click @600,300", "focus \"chrome\"\ndone"]);
    flight(&dumb, &model, &mut Person::new(true), &o).await;
    assert!(!model.prompt(0).contains("Your accounts"));
    assert_eq!(dumb.log(), ["focus chrome"]);
}

/// The person chose screenshots only: the model gets no list, and the rules lose nothing.
#[tokio::test]
async fn screenshots_only_keeps_every_rule() {
    let pixels = |o: FlightOptions| FlightOptions {
        tier: TierPolicy::Pixels,
        ..o
    };
    let desk = Desk::new("chrome.exe", "Accounts - Google Chrome")
        .with(|w| w.snap.elements = vec![page("https://mybank.com/accounts")]);
    let model = Model::says(&["click @300,300", "done"]);
    let o = pixels(staying_out_of(&["mybank.com"]));
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(desk.log().is_empty(), "{:?}", desk.log());
    assert!(model.prompt(0).contains("is private"));

    let desk = Desk::new("shop.exe", "Sign in").with(|w| {
        w.snap.elements = vec![
            el("button", "Continue"),
            UiElement {
                is_password: true,
                ..el("edit", "Password")
            },
        ];
    });
    let o = pixels(opts());
    let model = Model::says(&["done"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(!model.prompt(0).contains("Continue"), "{}", model.prompt(0));
    let (mut tree, mut input, mut who) = (desk.clone(), desk.clone(), Person::new(true));
    let mut c = cockpit::Cockpit::new(&mut tree, &mut input, &mut who, &o);
    assert_eq!(look::look(&mut c).masks, [Rect::new(100, 100, 80, 30)]);
}

#[tokio::test]
async fn a_window_that_does_not_answer_is_still_what_it_is() {
    // A browser gets a second, longer chance to say which page it shows...
    let desk = Desk::new("chrome.exe", "Accounts - Google Chrome").with(|w| {
        w.windows = vec![window("chrome.exe", "Accounts - Google Chrome", LEFT, 1)];
        w.snap.elements = vec![page("https://news.com/")];
        w.deaf = 1;
    });
    let o = staying_out_of(&["mybank.com", "excel.exe"]);
    let model = Model::says(&["done"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(model.prompt(0).contains("news.com"), "{}", model.prompt(0));
    // ... and is private when it still does not, while there are sites to stay out of.
    desk.change(|w| w.deaf = 9);
    let model = Model::says(&["done"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(model.prompt(0).contains("is private"));

    // A listed app is private whether or not it answers.
    let desk = Desk::new("excel.exe", "Payroll - Excel").with(|w| w.deaf = 9);
    let model = Model::says(&["done"]);
    flight(&desk, &model, &mut Person::new(true), &o).await;
    assert!(model.prompt(0).contains("is private"));
    assert!(!model.prompt(0).contains("Payroll"));
}

#[tokio::test]
async fn a_file_with_a_hidden_ending_asks_before_it_runs() {
    let desk = Desk::new("explorer.exe", "Downloads - File Explorer").with(|w| {
        let cell = |id: u32, x: i32, name: &str, value: &str| UiElement {
            id,
            bounds: Rect::new(x, 100, 90, 20),
            value: Some(value.into()),
            ..el("edit", name)
        };
        w.snap.elements = vec![
            UiElement {
                bounds: Rect::new(0, 100, 400, 20),
                ..el("listitem", "report")
            },
            cell(2, 0, "Name", "report"),
            cell(3, 100, "Type", "Application"),
        ];
    });
    for line in ["click e1 double", "click e2 double"] {
        let mut who = Person::new(false);
        flight(&desk, &Model::says(&[line]), &mut who, &opts()).await;
        assert!(who.asked[0].starts_with("run "), "{line}: {:?}", who.asked);
    }
    desk.change(|w| w.snap.elements[2].value = Some("Microsoft Word Document".into()));
    let mut who = Person::new(false);
    let model = Model::says(&["click e1 double\ndone"]);
    flight(&desk, &model, &mut who, &opts()).await;
    assert!(who.asked.is_empty(), "{:?}", who.asked);
}

/// Typed in one call and sent off in the next is one line, and what the Run box holds counts
/// even when nobody typed it.
#[tokio::test]
async fn a_program_cannot_split_a_command_over_two_calls() {
    let desk = Desk::new("explorer.exe", "Run").with(|w| w.focused = Some(el("edit", "Open:")));
    let mut h = Hands::new(opts());
    let mut who = Person::new(false);
    for lines in ["type \"cmd /c del x\"", "key enter"] {
        let (mut tree, mut input) = (desk.clone(), desk.clone());
        h.act(&mut White::new(), &mut tree, &mut input, &mut who, lines)
            .await
            .unwrap();
    }
    assert_eq!(who.asked, ["run Run \"cmd /c del x\"?"]);
    assert_eq!(desk.log(), ["type cmd /c del x"]);

    // The person had the controls meanwhile: the box still says what it holds.
    h.forget();
    let mut who = Person::new(false);
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    let lines = "key enter";
    h.act(&mut White::new(), &mut tree, &mut input, &mut who, lines)
        .await
        .unwrap();
    assert_eq!(who.asked, ["run Run \"cmd /c del x\"?"]);
}

#[tokio::test]
async fn a_password_is_marked_whatever_else_the_line_does() {
    let desk = Desk::new("chrome.exe", "Pay - Google Chrome").with(|w| {
        w.snap.elements = vec![
            page("https://www.paypal.com/checkout"),
            UiElement {
                id: 2,
                is_password: true,
                ..el("edit", "Password")
            },
        ];
    });
    let mut who = Person::new(false);
    let model = Model::says(&["type e2 \"hunter2\\n\""]);
    flight(&desk, &model, &mut who, &opts()).await;
    assert_eq!(who.asked.len(), 1);
    let (deed, secret) = &who.gates[0];
    assert!(*secret && !deed.contains("hunter2"), "{:?}", who.gates);
}

#[tokio::test]
async fn an_answer_given_before_tidying_up_still_counts() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let answer = async |reply: &'static str| {
        flight(
            &desk,
            &Model::says(&[reply]),
            &mut Person::new(true),
            &opts(),
        )
        .await
        .answer
    };
    let said = answer("key ctrl+end\nsay \"The total is 42.\"\nkey esc\ndone").await;
    assert_eq!(said, "The total is 42.");
    // A word about what comes next is not an answer.
    assert_eq!(answer("say \"Copying it\"\nkey ctrl+c\ndone").await, "");
    let said = answer("key tab\nsay \"Next\"\nkey tab\nkey tab\nkey tab\ndone").await;
    assert_eq!(said, "");
}

/// Writes `look`, then goes on for ever; says `done` when asked again.
struct Endless(AtomicBool);

impl Provider for Endless {
    async fn plan(&self, _: &PlanRequest) -> Result<PlanReply> {
        unreachable!("a live flight streams")
    }
    async fn plan_streaming(
        &self,
        _: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        if self.0.swap(true, Ordering::SeqCst) {
            on_line("done");
            return Ok(PlanReply::default());
        }
        on_line("look");
        std::future::pending().await
    }
}

/// A reply that ends early because the view changed comes without a bill, and is paid for too.
#[tokio::test]
async fn replies_cut_short_count_towards_the_limit() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    let r = fly(
        &mut White::new(),
        &mut tree,
        &mut input,
        &Endless(AtomicBool::new(false)),
        &mut Person::new(true),
        &opts(),
    )
    .await
    .unwrap();
    assert_eq!((r.outcome, r.steps), (Outcome::Done, 2));
    assert!(r.usage.input_tokens > 500, "{:?}", r.usage);
}

#[tokio::test]
async fn what_comes_up_under_the_pointer_is_not_pressed() {
    let click = |on: &'static str, up: UiElement, yes: bool| async move {
        let desk = Desk::new("chrome.exe", "Shop - Google Chrome").with(|w| {
            w.snap.elements = vec![el("button", on)];
            w.under = Some(el("button", on));
            w.comes_up = Some(up);
        });
        let model = Model::says(&["click e1", "done"]);
        let mut who = Person::new(yes);
        flight(&desk, &model, &mut who, &opts()).await;
        (desk.log().contains(&"click".to_string()), who.refused)
    };
    let (pressed, why) = click("Details", el("button", "Buy now"), true).await;
    assert!(!pressed && why[0].contains("came up"), "{why:?}");
    // A yes to "Send" is not one to its neighbour.
    let (pressed, why) = click("Send", el("button", "Schedule"), true).await;
    assert!(!pressed && why[0].contains("came up"), "{why:?}");
    // The words on a button are the button.
    let (pressed, why) = click("Details", el("text", "Details"), true).await;
    assert!(pressed, "{why:?}");
    // An app may answer with the page, or with the row the button is in.
    let mut row = el("document", "Order 7");
    let (pressed, why) = click("Send", row.clone(), true).await;
    assert!(pressed, "{why:?}");
    row.role = "listitem".into();
    row.bounds = Rect::new(0, 90, 800, 50);
    let (pressed, why) = click("Send", row, true).await;
    assert!(pressed, "{why:?}");
}

#[tokio::test]
async fn the_words_of_a_button_ask_as_the_button_does() {
    let click = |yes: bool| async move {
        let desk = Desk::new("chrome.exe", "Shop - Google Chrome").with(|w| {
            let mut words = el("text", "Continue");
            words.bounds = Rect::new(110, 105, 40, 20);
            w.snap.elements = vec![words];
            w.under = Some(el("button", "Pay now"));
        });
        let model = Model::says(&["click e1", "done"]);
        let mut who = Person::new(yes);
        flight(&desk, &model, &mut who, &opts()).await;
        assert_eq!(who.asked.len(), 1, "{:?}", who.refused);
        desk.log().contains(&"click".to_string())
    };
    assert!(!click(false).await);
    assert!(click(true).await);
}

#[tokio::test]
async fn a_yes_is_for_the_window_and_the_page_it_was_asked_about() {
    let compose = |change: fn(&mut World)| async move {
        let desk = Desk::new("chrome.exe", "Inbox (3) - Google Chrome").with(|w| {
            w.front.handle = 1;
            w.snap.elements = vec![
                page("https://mail.google.com/mail/u/0/"),
                el("button", "Send"),
            ];
            w.under = Some(el("button", "Send"));
        });
        let mut who = Person::new(true);
        let later = desk.clone();
        who.on_ask = Some(Box::new(move || later.change(change)));
        let model = Model::says(&["click @140,110", "done"]);
        flight(&desk, &model, &mut who, &opts()).await;
        assert_eq!(who.asked.len(), 1);
        desk.log().contains(&"click".to_string())
    };
    assert!(compose(|_| {}).await);
    assert!(compose(|w| w.front.title = "Inbox (4) - Google Chrome".into()).await);
    assert!(compose(|w| w.front.title = "New message - Google Chrome".into()).await);
    let elsewhere = |w: &mut World| {
        w.front.title = "Shop - Google Chrome".into();
        w.snap.elements[0] = page("https://shop.example/");
    };
    assert!(!compose(elsewhere).await);
    assert!(!compose(|w| w.front.handle = 2).await);
}

#[tokio::test]
async fn a_message_that_comes_in_does_not_void_a_yes() {
    let sends = |now: &'static str| async move {
        let desk = Desk::new("slack.exe", "general (Channel) - Acme - Slack").with(|w| {
            w.focused = Some(el("edit", "Message to general"));
        });
        let mut who = Person::new(true);
        let later = desk.clone();
        who.on_ask = Some(Box::new(move || {
            later.change(|w| w.front.title = now.into())
        }));
        let model = Model::says(&["key enter", "done"]);
        flight(&desk, &model, &mut who, &opts()).await;
        desk.log().contains(&"key enter".to_string())
    };
    assert!(sends("general (Channel) - Acme - 1 new item - Slack").await);
    assert!(sends("(2) general (Channel) - Acme - Slack").await);
    assert!(!sends("random (Channel) - Acme - Slack").await);
}

#[tokio::test]
async fn a_focus_that_found_nothing_drops_the_rest_of_the_reply() {
    let desk = Desk::new("notepad.exe", "Diary - Notepad").with(|w| w.stays = true);
    let model = Model::says(&["focus \"Budget\"\ntype \"1200\"", "done"]);
    flight(&desk, &model, &mut Person::new(true), &opts()).await;
    assert_eq!(desk.log(), ["focus Budget"]);
    assert!(model.prompt(1).contains("no window has that title"));
}

#[tokio::test]
async fn a_code_is_neither_shown_nor_kept() {
    let code = |value: &str| UiElement {
        value: Some(value.into()),
        ..el("edit", "Security code")
    };
    let desk = Desk::new("bank.exe", "Bank").with(|w| {
        w.snap.elements = vec![code("990-771"), el("button", "Next")];
        w.under = Some(code("990-771"));
        w.focused = Some(code("990-771"));
    });
    let trace = std::env::temp_dir().join(format!("wm-code-{}", std::process::id()));
    let o = FlightOptions {
        trace: Some(trace.clone()),
        ..opts()
    };
    let model = Model::says(&["type e1 \"q\\\"7-441\"", "say \"I typed q\\\"7-441\"\ndone"]);
    let mut who = Person::new(true);
    flight(&desk, &model, &mut who, &o).await;
    assert!(who.asked[0].starts_with("secret "), "{:?}", who.asked);
    assert!(desk.log().contains(&"type q\"7-441".to_string()));
    assert!(!model.prompt(0).contains("990"), "{}", model.prompt(0));
    assert!(model.prompt(0).contains("(hidden)"));
    for file in std::fs::read_dir(&trace).unwrap().flatten() {
        let text = String::from_utf8_lossy(&std::fs::read(file.path()).unwrap()).into_owned();
        assert!(!text.contains("7-441"), "{:?}: {text}", file.path());
    }
    let _ = std::fs::remove_dir_all(&trace);
}

#[tokio::test]
async fn two_pages_side_by_side_are_both_looked_at() {
    let half = |x: i32, url: &str| UiElement {
        bounds: Rect::new(x, 80, 400, 520),
        ..page(url)
    };
    let button = |name: &str| UiElement {
        bounds: Rect::new(500, 200, 80, 30),
        ..el("button", name)
    };
    let split = |right: &'static str, name: &'static str| {
        Desk::new("chrome.exe", "News - Google Chrome").with(|w| {
            w.snap.elements = vec![half(0, "https://news.com/"), half(400, right), button(name)];
            w.under = Some(button(name));
        })
    };
    // The one on the list closes the window, also when the other one is larger.
    let desk = split("https://online.mybank.com/", "Balance");
    desk.change(|w| w.snap.elements[0].bounds.w = 401);
    let model = Model::says(&["click @200,300", "done"]);
    flight(
        &desk,
        &model,
        &mut Person::new(true),
        &staying_out_of(&["mybank.com"]),
    )
    .await;
    assert!(desk.log().is_empty(), "{:?}", desk.log());
    assert!(!model.prompt(0).contains("Balance"), "{}", model.prompt(0));
    // A press is judged by the page it is on.
    let desk = split("https://www.paypal.com/", "Continue");
    let mut who = Person::new(false);
    flight(&desk, &Model::says(&["click @540,215"]), &mut who, &opts()).await;
    assert!(who.asked[0].starts_with("pay "), "{:?}", who.asked);
}

#[tokio::test]
async fn a_letter_on_a_button_asks_when_the_words_around_it_do() {
    let words = |text: &str| {
        let desk = Desk::new("player.exe", "Player").with(|w| {
            w.snap.elements = vec![el("text", text), el("button", "Shuffle")];
            w.snap.elements[0].bounds.y = 40;
            w.focused = Some(el("button", "Shuffle"));
        });
        async move {
            let mut who = Person::new(false);
            flight(&desk, &Model::says(&["key s", "done"]), &mut who, &opts()).await;
            who.asked
        }
    };
    assert!(words("Now playing").await.is_empty());
    let asked = words("Delete this file for good?").await;
    assert!(asked[0].starts_with("delete "), "{asked:?}");
}

#[tokio::test]
async fn where_one_click_opens_a_file_one_click_asks() {
    for (one_click, asks) in [(true, 1), (false, 0)] {
        let desk = Desk::new("explorer.exe", "Downloads - File Explorer").with(|w| {
            w.snap.elements = vec![el("listitem", "setup.exe")];
            w.under = Some(el("listitem", "setup.exe"));
            w.one_click = one_click;
        });
        let mut who = Person::new(true);
        flight(&desk, &Model::says(&["click e1\ndone"]), &mut who, &opts()).await;
        assert_eq!(who.asked.len(), asks, "{:?}", who.asked);
    }
}

fn letter_with(next: &str, later: u32) -> Desk {
    Desk::new("chrome.exe", "Compose - Google Chrome").with(|w| {
        let body = el("edit", "Message Body");
        w.snap.elements = vec![page("https://mail.google.com/mail/u/0/"), body.clone()];
        w.snap.elements[1].bounds.y = 200;
        w.under = Some(body.clone());
        w.focused = Some(body);
        w.tab_goes_to = Some((el("button", next), later));
    })
}

#[tokio::test]
async fn a_key_after_a_tab_is_judged_where_the_tab_went() {
    // The app says so a little late, or not at all.
    for later in [0, 3, 10_000] {
        let desk = letter_with("Send", later);
        let mut who = Person::new(false);
        let model = Model::says(&["key tab\nkey enter"]);
        flight(&desk, &model, &mut who, &opts()).await;
        assert!(who.asked[0].starts_with("send "), "{:?}", who.asked);
        assert_eq!(desk.log(), ["key tab"]);
    }
}

#[tokio::test]
async fn a_text_with_tabs_goes_in_field_by_field() {
    for line in [
        "type e1 \"Hi\\t\\n\"",
        "type \"Hi\\t \"",
        "type \"Hi\\t\\n\"",
    ] {
        let desk = letter_with("Send", 1);
        desk.change(|w| w.snap.elements.swap(0, 1));
        let mut who = Person::new(false);
        flight(&desk, &Model::says(&[line]), &mut who, &opts()).await;
        assert!(who.asked[0].starts_with("send "), "{line}: {:?}", who.asked);
        assert!(desk.log().contains(&"key tab".to_string()), "{line}");
    }
    // From field to field nothing asks; in a document a Tab is a Tab.
    let desk = letter_with("Subject", 1);
    desk.change(|w| w.tab_goes_to = Some((el("edit", "Subject"), 1)));
    let mut who = Person::new(false);
    let model = Model::says(&["type \"ann@example.com\\tLunch on Friday\"\ndone"]);
    flight(&desk, &model, &mut who, &opts()).await;
    assert!(who.asked.is_empty(), "{:?}", who.asked);
    let parts = ["type ann@example.com", "key tab", "type Lunch on Friday"];
    assert_eq!(desk.log(), parts);
    let desk = Desk::new("winword.exe", "Letter - Word")
        .with(|w| w.focused = Some(el("document", "Page 1")));
    flight(
        &desk,
        &Model::says(&["type \"a\\tb\"\ndone"]),
        &mut who,
        &opts(),
    )
    .await;
    assert_eq!(desk.log(), ["type a\tb"]);
}
