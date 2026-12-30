//! Flights over the real screen with hands that touch nothing, to time what Wingmode adds
//! around the model.

use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wingmode_agent::{
    FlightEvent, FlightOptions, Operator, PhysicalApproval, ReviewRequest, TierPolicy, fly,
};
use wingmode_capture::Following;
use wingmode_core::{
    Chord, Foreground, Injector, Motion, MouseButton, PlanReply, PlanRequest, Point, Provider,
    Result, UiTree,
};
use wingmode_models::Setup;

use super::ms;
use super::report::Row;

/// A task every front window can take, that no rule holds.
const TASK: &str = "scroll down";

/// Notes when the first action arrives, and does nothing.
#[derive(Default)]
struct StillHands(Option<Instant>);

impl StillHands {
    fn touch(&mut self) -> Result<()> {
        self.0.get_or_insert_with(Instant::now);
        Ok(())
    }
}

impl Injector for StillHands {
    fn pointer_move(&mut self, _: Point, _: Motion) -> Result<()> {
        self.touch()
    }
    fn button(&mut self, _: MouseButton, _: bool) -> Result<()> {
        self.touch()
    }
    fn click(&mut self, _: MouseButton, _: u8) -> Result<()> {
        self.touch()
    }
    fn scroll(&mut self, _: i32, _: i32) -> Result<()> {
        self.touch()
    }
    fn key(&mut self, _: &Chord) -> Result<()> {
        self.touch()
    }
    fn type_text(&mut self, _: &str) -> Result<()> {
        self.touch()
    }
    fn focus_window(&mut self, _: &str) -> Result<Option<String>> {
        self.touch()?;
        Ok(None)
    }
    fn release_all(&mut self) -> Result<()> {
        Ok(())
    }
    fn foreground(&mut self) -> Option<Foreground> {
        wingmode_input::foreground()
    }
}

/// Answers at once, and notes when it was asked.
#[derive(Default)]
struct Instantly(Mutex<Option<Instant>>);

impl Provider for Instantly {
    async fn plan(&self, _: &PlanRequest) -> Result<PlanReply> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        Ok(PlanReply {
            text: "scroll down 3\ndone".into(),
            ..PlanReply::default()
        })
    }
}

/// Says no to every hold.
struct Nobody<'a>(&'a Cell<Option<String>>);

impl Operator for Nobody<'_> {
    fn confirm(&mut self, _: &ReviewRequest) -> Option<PhysicalApproval> {
        None
    }
    fn stop_requested(&mut self) -> bool {
        false
    }
    fn touched(&mut self) -> bool {
        false
    }
    fn event(&mut self, ev: FlightEvent<'_>) {
        if let FlightEvent::Skipped { why, .. } = ev {
            self.0.set(Some(why.into()));
        }
    }
}

/// What a flight looks through.
struct Bench {
    rt: tokio::runtime::Runtime,
    screen: Following,
    tree: Box<dyn UiTree>,
}

impl Bench {
    /// One flight: when it started, and when its first action arrived.
    fn once<P: Provider + Sync>(
        &mut self,
        model: &P,
        opts: &FlightOptions,
    ) -> anyhow::Result<(Instant, Instant)> {
        let mut hands = StillHands::default();
        let skipped = Cell::new(None);
        let start = Instant::now();
        self.rt.block_on(fly(
            &mut self.screen,
            &mut self.tree,
            &mut hands,
            model,
            &mut Nobody(&skipped),
            opts,
        ))?;
        let why = skipped.take().unwrap_or_default();
        let acted = hands
            .0
            .ok_or_else(|| anyhow::anyhow!("no action ran. {why}"))?;
        Ok((start, acted))
    }
}

fn options(tier: TierPolicy, reflex: bool) -> FlightOptions {
    let mut o = FlightOptions::new(TASK);
    o.live = true;
    o.tier = tier;
    o.reflex = reflex;
    o.max_steps = 1;
    o
}

pub fn bench(runs: u32, online: bool) -> anyhow::Result<Vec<Row>> {
    let mut b = Bench {
        rt: tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?,
        screen: Following::open()?,
        tree: crate::platform::tree(),
    };
    let runs = runs.max(1);
    let app = wingmode_input::foreground()
        .map(|f| wingmode_core::app_name(&f.app))
        .unwrap_or_default();
    let mut rows = Vec::new();

    let o = options(TierPolicy::Auto, true);
    let mut took = Vec::new();
    for _ in 0..runs {
        let (start, acted) = b.once(&Instantly::default(), &o)?;
        took.push(ms(acted - start));
    }
    rows.push(
        Row::of("\"Scroll down\" to the wheel, no model", took)
            .target(30.0)
            .note(app.clone()),
    );

    for (name, tier) in [
        ("Request to question, controls only", TierPolicy::Tree),
        ("Request to question, with a picture", TierPolicy::Both),
    ] {
        let o = options(tier, false);
        let (mut asked, mut answered) = (Vec::new(), Vec::new());
        for _ in 0..runs {
            let model = Instantly::default();
            let (start, acted) = b.once(&model, &o)?;
            let at = model
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or(start);
            asked.push(ms(at - start));
            answered.push(ms(acted - at));
        }
        rows.push(Row::of(name, asked).note(app.clone()));
        if tier == TierPolicy::Both {
            rows.push(Row::of("The model's first line to the mouse", answered));
        }
    }

    if online {
        let setup = Setup::new(&wingmode_config::Settings::load())?;
        let model = setup.connect()?;
        b.rt.block_on(model.check_credentials())?;
        b.rt.block_on(model.warm());
        let o = options(TierPolicy::Auto, false);
        let mut took = Vec::new();
        for i in 0..6 {
            let (start, acted) = b.once(&model, &o)?;
            // The first one also fills the prompt cache.
            if i > 0 {
                took.push(ms(acted - start));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        rows.push(
            Row::of("Request to first action, real model", took)
                .target(700.0)
                .note(format!(
                    "{} {}, effort {}",
                    setup.name, setup.model, setup.effort
                )),
        );
    }
    Ok(rows)
}
