//! The eyes and hands another program uses: the same rules, and answers it can plan from.

use std::time::Duration;

use wingmode_core::{Foreground, Rect, WindowInfo};
use wingmode_safety::Policy;

use super::hands::{Acted, Hands, Sight};
use super::tests_world::{Desk, Person, White, el, opts};
use super::*;

fn mail() -> Desk {
    Desk::new("notepad.exe", "Untitled - Notepad").with(|w| {
        w.snap.elements = vec![el("button", "Send")];
        w.under = Some(el("button", "Send"));
        w.windows = vec![
            window("notepad.exe", "Untitled - Notepad", true),
            window("signal.exe", "Alice", false),
        ];
    })
}

fn window(app: &str, title: &str, front: bool) -> WindowInfo {
    WindowInfo {
        app: app.into(),
        title: title.into(),
        front,
        bounds: Rect::new(0, 0, 800, 600),
        ..WindowInfo::default()
    }
}

fn hands() -> Hands {
    Hands::new(FlightOptions {
        policy: Policy {
            deny: vec!["signal.exe".into()],
            ..Policy::default()
        },
        ..opts()
    })
}

async fn look(h: &mut Hands, desk: &Desk, picture: bool) -> Sight {
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    let mut who = Person::new(false);
    h.look(&mut White::new(), &mut tree, &mut input, &mut who, picture)
        .await
        .unwrap()
}

async fn act(h: &mut Hands, desk: &Desk, who: &mut Person, lines: &str) -> Result<Acted> {
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    h.act(&mut White::new(), &mut tree, &mut input, who, lines)
        .await
}

#[tokio::test]
async fn a_look_lists_controls_and_windows_but_no_private_ones() {
    let desk = mail();
    let seen = look(&mut hands(), &desk, false).await;
    assert!(seen.text.contains("Send"), "{}", seen.text);
    assert!(seen.text.contains("Untitled - Notepad"), "{}", seen.text);
    assert!(!seen.text.contains("Alice"), "{}", seen.text);
    assert!(seen.picture.is_none());

    let seen = look(&mut hands(), &desk, true).await;
    let picture = seen.picture.expect("a screenshot was asked for");
    assert_eq!(&picture.jpeg[..2], [0xff, 0xd8]);
    assert!(
        seen.text
            .contains(&format!("{}x{}", picture.width, picture.height)),
        "{}",
        seen.text
    );
}

#[tokio::test]
async fn a_private_window_in_front_shows_nothing_and_takes_nothing() {
    let desk = mail().with(|w| {
        w.front = Foreground {
            app: "signal.exe".into(),
            title: "Alice".into(),
            ..Foreground::default()
        };
        w.snap.app = "signal.exe".into();
        w.snap.title = "Alice".into();
        w.snap.elements = vec![el("text", "see you at nine")];
    });
    let mut h = hands();
    let seen = look(&mut h, &desk, false).await;
    assert!(seen.text.contains("private"), "{}", seen.text);
    assert!(!seen.text.contains("nine"), "{}", seen.text);
    let done = act(&mut h, &desk, &mut Person::new(true), "type \"hi\"").await;
    assert!(done.unwrap().ended.is_none());
    assert!(desk.log().is_empty(), "{:?}", desk.log());
}

#[tokio::test]
async fn lines_run_and_come_back_as_notes() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad")
        .with(|w| w.focused = Some(el("document", "Text editor")));
    let mut who = Person::new(false);
    let done = act(&mut hands(), &desk, &mut who, "type \"hello\"\nkey ctrl+a")
        .await
        .unwrap();
    assert_eq!(desk.log(), ["type hello", "key ctrl+a"]);
    assert_eq!(done.notes.len(), 2, "{:?}", done.notes);
    assert!(done.ended.is_none());
    assert!(who.asked.is_empty());
}

#[tokio::test]
async fn only_the_person_answers_a_hold() {
    let desk = mail();
    let mut h = hands();
    look(&mut h, &desk, false).await;
    let mut who = Person::new(false);
    let done = act(&mut h, &desk, &mut who, "click e1\ntype \"after\"")
        .await
        .unwrap();
    assert_eq!(done.ended, Some(Outcome::Declined));
    assert_eq!(who.asked.len(), 1);
    assert!(desk.log().is_empty(), "{:?}", desk.log());

    let mut who = Person::new(true);
    let done = act(&mut h, &desk, &mut who, "click e1").await.unwrap();
    assert!(done.ended.is_none(), "{done:?}");
    assert_eq!(desk.log(), ["click"]);
}

#[tokio::test]
async fn lines_that_make_no_sense_run_nothing() {
    let desk = mail();
    let mut who = Person::new(true);
    for lines in ["", "please click the button", &"key tab\n".repeat(21)] {
        assert!(
            act(&mut hands(), &desk, &mut who, lines).await.is_err(),
            "{lines:?}"
        );
    }
    assert!(desk.log().is_empty(), "{:?}", desk.log());
}

#[tokio::test]
async fn an_id_from_an_old_look_is_found_again_first() {
    let desk = Desk::new("setup.exe", "Setup").with(|w| {
        w.snap.elements = vec![el("button", "Back")];
    });
    let mut h = hands();
    look(&mut h, &desk, false).await;
    desk.change(|w| w.snap.elements = vec![el("button", "Uninstall")]);
    h.age(Duration::from_secs(60));
    let mut who = Person::new(true);
    let done = act(&mut h, &desk, &mut who, "click e1").await.unwrap();
    assert!(desk.log().is_empty(), "{:?}", desk.log());
    assert!(done.notes[0].contains("gone"), "{:?}", done.notes);
}

#[tokio::test]
async fn what_ran_before_a_failure_is_still_told() {
    let desk = mail().with(|w| w.jammed = true);
    let mut who = Person::new(true);
    let lines = "key tab\nscroll down 3\nkey tab";
    let done = act(&mut hands(), &desk, &mut who, lines).await.unwrap();
    assert_eq!(done.notes.len(), 2, "{:?}", done.notes);
    assert!(done.notes[1].contains("failed"), "{:?}", done.notes);
    assert_eq!(desk.log(), ["key tab"]);
    let first = act(&mut hands(), &desk, &mut who, "scroll down 3").await;
    assert!(first.is_err());
}
