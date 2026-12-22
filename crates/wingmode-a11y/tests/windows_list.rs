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

/// Prints whether Explorer opens files at one click, to compare with its options.
#[cfg(windows)]
#[test]
#[ignore]
fn tells_how_explorer_opens_files() {
    use wingmode_core::UiTree;
    let mut tree = wingmode_a11y::UiaTree::new().unwrap();
    println!("opens at one click: {}", tree.opens_on_click());
}
