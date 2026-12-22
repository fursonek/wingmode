//! `cargo test -p wingmode-a11y --test pages_behind -- --ignored --nocapture`: how many web
//! pages each open browser window shows, and how long reading their addresses takes. The
//! addresses themselves are not printed.

#![cfg(windows)]

use wingmode_core::UiTree;

#[test]
#[ignore]
fn counts_the_pages_in_browser_windows() {
    let mut tree = wingmode_a11y::UiaTree::new().expect("the accessibility API");
    for w in tree.windows() {
        let browser = ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe"];
        if !browser.contains(&w.app.as_str()) || w.minor {
            continue;
        }
        let t = std::time::Instant::now();
        let pages = tree.pages_in(&w);
        println!(
            "{} minimized={} pages={} in {:.1} ms",
            w.app,
            w.minimized,
            pages.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
}
