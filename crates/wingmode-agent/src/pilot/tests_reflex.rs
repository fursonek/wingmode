//! Requests that need no model, and those that need no look at the screen either.

use std::time::Duration;

use wingmode_core::{Rect, UiElement, UiSnapshot, UiTree, WindowInfo};

use super::tests_world::*;
use super::*;

/// Counts how often it is read.
struct Counted(Desk, u32);

impl UiTree for Counted {
    fn snapshot(&mut self, budget: Duration) -> Result<UiSnapshot> {
        self.1 += 1;
        self.0.snapshot(budget)
    }
    fn windows(&mut self) -> Vec<WindowInfo> {
        self.0.windows()
    }
}

/// Flies `task` in `desk` with a model that only says "done": what happened, how often the
/// controls were read and whether the model was asked.
async fn say(desk: &Desk, task: &str) -> (Vec<String>, u32, bool) {
    let mut tree = Counted(desk.clone(), 0);
    let model = Model::says(&["done"]);
    let o = FlightOptions {
        task: task.into(),
        reflex: true,
        ..opts()
    };
    let r = fly(
        &mut White::new(),
        &mut tree,
        &mut desk.clone(),
        &model,
        &mut Person::new(false),
        &o,
    )
    .await
    .unwrap();
    assert_eq!(r.outcome, Outcome::Done, "{task}");
    let log = desk.take_log();
    (log, tree.1, !model.asked.lock().unwrap().is_empty())
}

#[tokio::test]
async fn scrolling_and_shortcuts_do_not_wait_for_a_look() {
    let desk = Desk::new("discord.exe", "general - Discord");
    assert_eq!(
        say(&desk, "scroll down").await,
        (vec!["scroll".into()], 0, false)
    );
    assert_eq!(
        say(&desk, "copy that").await,
        (vec!["key ctrl+c".into()], 0, false)
    );
}

#[tokio::test]
async fn a_name_to_click_is_looked_for_first() {
    let desk = Desk::new("notepad.exe", "notes").with(|w| {
        w.snap.elements = vec![UiElement {
            bounds: Rect::new(10, 10, 40, 20),
            ..el("menuitem", "File")
        }];
        w.under = Some(el("menuitem", "File"));
    });
    let (log, looks, asked) = say(&desk, "click File").await;
    assert_eq!((log, asked), (vec!["click".to_string()], false));
    assert!(looks > 0);
}

#[tokio::test]
async fn a_browser_is_read_first_and_a_private_page_left_alone() {
    let page = |url: &str| {
        let mut page = el("document", "Accounts");
        page.bounds = Rect::new(0, 80, 800, 520);
        page.value = Some(url.into());
        page
    };
    let desk = Desk::new("chrome.exe", "News - Google Chrome")
        .with(|w| w.snap.elements = vec![page("https://example.com/news")]);
    let (log, looks, asked) = say(&desk, "scroll down").await;
    assert_eq!((log, asked), (vec!["scroll".to_string()], false));
    assert!(looks > 0, "the address had to be read");

    let desk = Desk::new("chrome.exe", "Vaults - Google Chrome")
        .with(|w| w.snap.elements = vec![page("https://vault.bitwarden.com/#/vault")]);
    let (log, _, asked) = say(&desk, "scroll down").await;
    assert!(log.is_empty(), "nothing is done in a private page: {log:?}");
    assert!(asked);
}
