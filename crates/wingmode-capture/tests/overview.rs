//! `cargo test -p wingmode-capture --test overview -- --ignored --nocapture`: grabs every
//! monitor in one frame and prints its size (nothing is saved).
#[cfg(windows)]
#[test]
#[ignore]
fn overview_covers_every_monitor() {
    use wingmode_core::ScreenSource;
    let mut s = wingmode_capture::Following::open().unwrap();
    let t = std::time::Instant::now();
    let Some(f) = s.overview().unwrap() else {
        println!("one monitor: no overview");
        return;
    };
    let lit = f
        .data
        .chunks(4)
        .filter(|p| p[0] > 8 || p[1] > 8 || p[2] > 8)
        .count();
    println!(
        "{}x{} at {:?} in {:?}, {:.0}% not black",
        f.width,
        f.height,
        f.monitor.bounds,
        t.elapsed(),
        lit as f64 * 100.0 / (f.width * f.height) as f64
    );
    assert_eq!(f.width as i32, f.monitor.bounds.w);
}
