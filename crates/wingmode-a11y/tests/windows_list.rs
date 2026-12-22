//! `cargo test -p wingmode-a11y --test windows_list -- --ignored --nocapture`: lists the open
//! windows' apps (not their titles) to check the filter.
#[cfg(windows)]
#[test]
#[ignore]
fn lists_open_windows() {
    let w = wingmode_a11y::list_windows();
    for x in &w {
        println!(
            "{} front={} min={} title_len={}",
            x.app,
            x.front,
            x.minimized,
            x.title.len()
        );
    }
    assert!(!w.is_empty());
}
