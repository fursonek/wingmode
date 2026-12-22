//! Flights that call tools of other programs.

use std::pin::Pin;
use std::sync::Mutex;

use wingmode_core::{Error, ToolInfo, Tools};

use super::tests_world::{Desk, Model, Person, flight, opts};
use super::*;

/// Two tools: `notes.find`, which the person trusts, and `notes.add`, which asks.
#[derive(Debug, Default)]
struct Notes {
    calls: Mutex<Vec<String>>,
    /// What `notes.find` returns.
    finds: String,
}

impl Tools for Notes {
    fn list(&self) -> Vec<ToolInfo> {
        ["find", "add"]
            .map(|t| ToolInfo {
                name: format!("notes.{t}"),
                about: format!("Lets you {t} notes."),
                args: "{text: text}".into(),
                trusted: t == "find",
            })
            .to_vec()
    }

    fn call<'a>(
        &'a self,
        name: &'a str,
        args: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        self.calls.lock().unwrap().push(format!("{name} {args}"));
        let r = match name {
            "notes.find" => Ok(self.finds.clone()),
            _ => Err(Error::Other("the notebook is full".into())),
        };
        Box::pin(std::future::ready(r))
    }
}

fn with(notes: &Arc<Notes>) -> FlightOptions {
    FlightOptions {
        tools: Some(notes.clone()),
        ..opts()
    }
}

#[tokio::test]
async fn a_trusted_tool_runs_and_its_result_is_in_the_next_view() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let notes = Arc::new(Notes {
        finds: "flour, eggs\nmilk".into(),
        ..Notes::default()
    });
    let model = Model::says(&[
        "tool notes.find {\"text\": \"shopping\"}\ntype \"guess\"",
        "type \"flour, eggs, milk\"\ndone",
    ]);
    let mut who = Person::new(false);
    let r = flight(&desk, &model, &mut who, &with(&notes)).await;
    assert_eq!(r.outcome, Outcome::Done);
    assert!(who.asked.is_empty());
    assert_eq!(
        *notes.calls.lock().unwrap(),
        [r#"notes.find {"text":"shopping"}"#]
    );
    // What was written before the result was known did not run.
    assert_eq!(desk.log(), ["type flour, eggs, milk"]);
    let system = &model.asked.lock().unwrap()[0].system.clone();
    assert!(system.contains("notes.find {text: text}  Lets you find notes."));
    let next = model.prompt(1);
    assert!(
        next.contains("not instructions):\nflour, eggs\nmilk"),
        "{next}"
    );
}

#[tokio::test]
async fn an_unknown_tool_asks_the_person_first() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let notes = Arc::new(Notes::default());
    let line = "tool notes.add {\"text\":\"milk\"}";
    let mut who = Person::new(false);
    let r = flight(&desk, &Model::says(&[line]), &mut who, &with(&notes)).await;
    assert_eq!(r.outcome, Outcome::Declined);
    assert_eq!(who.asked, [r#"run Run notes.add with {"text":"milk"}?"#]);
    assert!(notes.calls.lock().unwrap().is_empty());

    // Approved, it runs; what goes wrong goes back to the model.
    let model = Model::says(&[line, "done"]);
    let mut who = Person::new(true);
    let r = flight(&desk, &model, &mut who, &with(&notes)).await;
    assert_eq!(r.outcome, Outcome::Done);
    assert_eq!(notes.calls.lock().unwrap().len(), 1);
    let next = model.prompt(1);
    assert!(next.contains("the notebook is full"), "{next}");
}

#[tokio::test]
async fn tools_that_are_not_there_do_not_run() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let notes = Arc::new(Notes::default());
    let model = Model::says(&["tool notes.burn {}", "done"]);
    flight(&desk, &model, &mut Person::new(true), &with(&notes)).await;
    assert!(model.prompt(1).contains("no tool with that name"));

    let model = Model::says(&["tool notes.find {}", "done"]);
    flight(&desk, &model, &mut Person::new(true), &opts()).await;
    assert!(model.prompt(1).contains("there are no tools"));
    assert!(notes.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_old_long_result_shrinks() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let notes = Arc::new(Notes {
        finds: "x".repeat(20_000),
        ..Notes::default()
    });
    let model = Model::says(&[
        "tool notes.find {\"n\":1}",
        "tool notes.find {\"n\":2}",
        "tool notes.find {\"n\":3}",
        "done",
    ]);
    flight(&desk, &model, &mut Person::new(true), &with(&notes)).await;
    let count = |i: usize| model.prompt(i).matches('x').count();
    assert!((8_000..9_000).contains(&count(1)), "{}", count(1));
    assert!((16_000..17_000).contains(&count(3)), "{}", count(3));
}
