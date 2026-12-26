use tiny_skia::{Color, Pixmap, Transform};

use super::size::{Message, listen_height};
use super::*;

fn anim_for(view: &IslandView) -> IslandAnim {
    let (w, h, mark) = island_target(view, false);
    IslandAnim {
        w,
        h,
        mark,
        level: 0.6,
        progress: 0.45,
        word_ages: vec![2.0; 40],
        lit_clock: 99,
        follow_left: 0.6,
        result_age: 2.0,
        group_alpha: [1.0; ALL_GROUP_COUNT],
        step_age: 2.0,
        ..IslandAnim::default()
    }
}

fn samples() -> Vec<(&'static str, IslandView)> {
    let steps = FlySteps {
        asked: "Write a shopping list for pancakes in Notepad and save it".into(),
        rows: vec![
            StepRow {
                text: "Opening Notepad".into(),
                state: StepState::Done,
            },
            StepRow {
                text: "Writing your list".into(),
                state: StepState::Now,
            },
        ],
        act: "type e3 \"Pancakes…\"".into(),
    };
    vec![
        ("idle", IslandView::Idle),
        (
            "hint",
            IslandView::Hint {
                keys: "Ctrl+Space".into(),
            },
        ),
        (
            "notice",
            IslandView::Notice {
                text: "Nothing heard. Try again, a little closer".into(),
                tone: Tone::Amber,
            },
        ),
        (
            "listen",
            IslandView::Listen {
                said: "Write a shopping list for pancakes in Notepad and".into(),
                tentative: 1,
                label: ListenLabel::Listening,
                level: 0.7,
            },
        ),
        (
            "think",
            IslandView::Listen {
                said: "Write a shopping list for pancakes in Notepad and save it".into(),
                tentative: 0,
                label: ListenLabel::Planning,
                level: 0.0,
            },
        ),
        (
            "fly",
            IslandView::Fly {
                step: "Writing your list".into(),
                count: "2 · 6s".into(),
                actions: 3,
                progress: 0.4,
                caption: None,
                steps: steps.clone(),
                passthrough: true,
                speaking: false,
            },
        ),
        (
            "fly-caption",
            IslandView::Fly {
                step: "Opening Notepad".into(),
                count: "1 · 2s".into(),
                actions: 1,
                progress: 0.2,
                caption: Some(Caption {
                    who: Speaker::Wingmode,
                    text: "On it.".into(),
                    lit: None,
                }),
                steps: steps.clone(),
                passthrough: false,
                speaking: true,
            },
        ),
        (
            "hold",
            IslandView::Hold {
                kicker: "Needs your OK".into(),
                meta: "Notepad · creates a new file".into(),
                question: "Save it to the Desktop as zakupy.txt?".into(),
                lit: None,
                verb: "Save".into(),
                danger: false,
                settled: true,
                reply: "No".into(),
                listening: true,
                level: 0.5,
                hint: "Say “no” to skip".into(),
                countdown: 0.7,
                speaking: false,
            },
        ),
        (
            "result",
            IslandView::Result {
                tone: ResultTone::Ok,
                lead: "Done".into(),
                meta: "4 steps · 9.8s · $0.0021".into(),
                message: "Your list is on the Desktop as zakupy.txt.".into(),
                lit: None,
                primary: None,
                show_trace: false,
                trace: vec!["key win".into(), "type e3".into()],
                copied: false,
                follow: Some(FollowUp {
                    listening: true,
                    level: 0.1,
                    secs: 7.0,
                    keys: "Ctrl+Space".into(),
                }),
                speaking: false,
            },
        ),
        (
            "error",
            IslandView::Result {
                tone: ResultTone::Error,
                lead: "Couldn't start".into(),
                meta: String::new(),
                message:
                    "Claude didn't accept the API key. Paste a new one in Settings, then try again."
                        .into(),
                lit: None,
                primary: Some("Open settings".into()),
                show_trace: true,
                trace: vec!["key win".into()],
                copied: false,
                follow: None,
                speaking: false,
            },
        ),
        (
            "scripts",
            IslandView::Listen {
                said: "Напиши Дмитрові «Гаразд» · Γράψε στον Νίκο · 小林さんに返信 · 안녕 · नमस्ते ✓"
                    .into(),
                tentative: 0,
                label: ListenLabel::Listening,
                level: 0.4,
            },
        ),
        (
            "type",
            IslandView::Type {
                text: "Write a shopping list".into(),
                empty: String::new(),
                focused: true,
                caret_on: true,
                caret: Caret { at: 8, from: 16 },
                live: true,
                only: Some("Notepad".into()),
            },
        ),
    ]
}

#[test]
fn every_state_renders_inside_its_canvas() {
    for (name, v) in samples() {
        let a = anim_for(&v);
        let f = render_island(&IslandSnapshot {
            view: &v,
            ghost: None,
            anim: &a,
            scale: 1.5,
            time: 1.3,
            hovered: None,
            animate: true,
        })
        .unwrap_or_else(|| panic!("{name} renders"));
        assert!(
            f.pixmap.width() > 0 && f.height_l >= a.h + PAD_TOP,
            "{name} fits"
        );
        assert!(
            f.hits.iter().any(|h| h.id == IslandHit::Glyph),
            "{name} has the mark"
        );
    }
}

#[test]
fn controls_have_hit_targets() {
    let s = samples();
    let find = |n: &str| {
        s.iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    let ids = |v: &IslandView| {
        let a = anim_for(v);
        render_island(&IslandSnapshot {
            view: v,
            ghost: None,
            anim: &a,
            scale: 1.0,
            time: 0.0,
            hovered: None,
            animate: false,
        })
        .unwrap()
        .hits
        .iter()
        .map(|h| h.id)
        .collect::<Vec<_>>()
    };
    assert!(ids(&find("hold")).contains(&IslandHit::Approve));
    assert!(ids(&find("hold")).contains(&IslandHit::Cancel));
    assert!(ids(&find("result")).contains(&IslandHit::Dismiss));
    assert!(ids(&find("type")).contains(&IslandHit::Send));
    assert!(ids(&find("type")).contains(&IslandHit::Mic));
    assert!(ids(&find("hint")).contains(&IslandHit::Keyboard));
    // Verify clicking the Mic center in typing mode resolves to Mic (not Input/Mode/Send/Body).
    let v = find("type");
    let a = anim_for(&v);
    for scale in [1.0, 1.5] {
        let f = render_island(&IslandSnapshot {
            view: &v,
            ghost: None,
            anim: &a,
            scale,
            time: 0.0,
            hovered: None,
            animate: false,
        })
        .unwrap();
        let mic = f.hits.iter().find(|h| h.id == IslandHit::Mic).unwrap();
        let (mx, my) = (mic.rect.0 + mic.rect.2 / 2.0, mic.rect.1 + mic.rect.3 / 2.0);
        let top = f
            .hits
            .iter()
            .rev()
            .find(|h| h.id != IslandHit::Body && h.contains(mx, my))
            .map(|h| h.id);
        assert_eq!(top, Some(IslandHit::Mic), "scale={scale}");
    }
    // A live flight lets clicks through: no stop button to miss.
    assert!(!ids(&find("fly")).contains(&IslandHit::Stop));
    assert!(ids(&find("fly-caption")).contains(&IslandHit::Stop));
}

#[test]
fn a_long_answer_is_set_to_read_and_leads_to_the_rest() {
    let card = |message: &str| {
        let v = IslandView::Result {
            tone: ResultTone::Ok,
            lead: "Done".into(),
            meta: String::new(),
            message: message.into(),
            lit: None,
            primary: None,
            show_trace: false,
            trace: Vec::new(),
            copied: false,
            follow: None,
            speaking: false,
        };
        let a = anim_for(&v);
        let f = render_island(&IslandSnapshot {
            view: &v,
            ghost: None,
            anim: &a,
            scale: 1.0,
            time: 0.0,
            hovered: None,
            animate: false,
        })
        .unwrap();
        (a.h, f.hits.iter().any(|h| h.id == IslandHit::Read))
    };
    let short = Message::set("Saved the list on the Desktop.");
    assert!(!short.to_read && !short.cut);
    let mail = "Hi Marta,\n\n\nFriday at ten works for me.\nSee you there.\n\nPiotr\n";
    let mail = Message::set(mail);
    // An empty line stays one, and only between others.
    assert_eq!(mail.lines.len(), 6, "{:?}", mail.lines);
    assert!(mail.to_read && !mail.cut);

    let (small, more) = card("Saved the list on the Desktop.");
    assert!(!more);
    let (tall, more) = card(&"Every word of a long answer. ".repeat(60));
    assert!(more && tall > small);
    // However long, it leaves most of a screen free.
    let (tallest, more) = card(&"Every word of a long answer.\n\n".repeat(4000));
    assert!(more && tallest < 400.0, "{tallest}");
}

#[test]
fn sizes_grow_with_content() {
    let short = island_target(
        &IslandView::Listen {
            said: "Hi".into(),
            tentative: 0,
            label: ListenLabel::Listening,
            level: 0.0,
        },
        false,
    );
    let long = island_target(
        &IslandView::Listen {
            said: "word ".repeat(60),
            tentative: 0,
            label: ListenLabel::Listening,
            level: 0.0,
        },
        false,
    );
    assert!(long.1 > short.1);
    // At most four lines of transcript.
    assert!(long.1 <= listen_height(&"w ".repeat(4)) + 4.0 * 23.0);
}

/// Writes a PNG per state for eyeballing: `cargo test -p wingmode-overlay island_samples -- --ignored`.
#[test]
#[ignore = "writes files"]
fn island_samples() {
    let dir = std::env::var("WINGMODE_SAMPLES").unwrap_or_else(|_| "target/island-samples".into());
    std::fs::create_dir_all(&dir).unwrap();
    for (name, v) in samples() {
        let mut a = anim_for(&v);
        if name == "fly-caption" {
            a.lit_clock = 1;
        }
        let f = render_island(&IslandSnapshot {
            view: &v,
            ghost: None,
            anim: &a,
            scale: 2.0,
            time: 0.6,
            hovered: None,
            animate: true,
        })
        .unwrap();
        // On a mid-grey so the shadow and the shape both show.
        let mut bg = Pixmap::new(f.pixmap.width(), f.pixmap.height()).unwrap();
        bg.fill(Color::from_rgba8(70, 62, 110, 255));
        bg.draw_pixmap(
            0,
            0,
            f.pixmap.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        std::fs::write(format!("{dir}/{name}.png"), encode_png(&bg)).unwrap();
    }
}

fn encode_png(pm: &Pixmap) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pm.data().len());
    for p in pm.pixels() {
        let c = p.demultiply();
        rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, pm.width(), pm.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    }
    out
}
