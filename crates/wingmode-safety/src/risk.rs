//! Layer 1 of the classification: deterministic rules, no model.
//!
//! The rules look at the action, the app in front, the web page in it, the element the action
//! lands on (by id or by asking what is under the point) and the element that has the
//! keyboard. Where the tree is blind, the current waypoint ("Sending the invoice") stands in.

use wingmode_core::{Action, Chord, Key, Modifier, MouseButton, RiskClass, Target};

use crate::commands::{self, Then, Written};
use crate::lists::*;

/// An accessibility element, as far as the rules care.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub role: String,
    pub name: String,
    /// What a field shows. A cell of a file list shows the file's name.
    pub value: Option<String>,
    pub is_password: bool,
    /// Part of the web page rather than of the browser around it. `true` outside browsers.
    pub in_page: bool,
}

impl Default for Element {
    fn default() -> Self {
        Self {
            role: String::new(),
            name: String::new(),
            value: None,
            is_password: false,
            in_page: true,
        }
    }
}

/// What activating an element amounts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A button, link or menu item: pressing it does what it says.
    Acts,
    /// A tick box: only accepting terms matters.
    Ticks,
    /// A row, tab or tree item: pressing it selects it.
    Picks,
    /// Text goes here.
    Field,
    /// A label, picture or container. Web pages often draw buttons this way.
    Label,
}

impl Element {
    pub(crate) fn kind(&self) -> Kind {
        match self.role.as_str() {
            "button" | "splitbutton" | "menuitem" | "link" => Kind::Acts,
            "checkbox" | "radiobutton" => Kind::Ticks,
            "listitem" | "treeitem" | "tabitem" | "dataitem" => Kind::Picks,
            "edit" | "combobox" | "document" | "spinner" | "slider" => Kind::Field,
            _ => Kind::Label,
        }
    }

    fn is_field(&self) -> bool {
        self.kind() == Kind::Field
    }

    pub(crate) fn name_has(&self, stems: &[&str]) -> bool {
        let n = norm(&self.name);
        stems.iter().any(|s| n.contains(s))
    }

    /// Enter here only searches or goes to an address.
    fn searches(&self) -> bool {
        self.is_field() && self.name_has(SEARCH_STEMS)
    }

    /// A password or a code goes in here: what is typed is neither shown nor written down.
    pub fn is_secret(&self) -> bool {
        self.is_password
            || (self.is_field() && !self.searches() && mentions(&self.name, SECRET_WORDS).is_some())
    }
}

/// What the rules can see around an action.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Foreground executable, lowercase (`outlook.exe`). Empty when unknown.
    pub app: String,
    pub title: String,
    /// What the action lands on: the element it names, or what is under its point.
    pub element: Option<Element>,
    /// What has the keyboard, for keys and for typing without a target.
    pub focused: Option<Element>,
    /// The address of the web page in front, when there is one.
    pub page: Option<String>,
    /// There is a web page in front, and its address could not be read.
    pub page_unknown: bool,
    /// The words around the element: the dialog's text, for a plain "OK" or "Yes"; the rest
    /// of the row, for a file in a list.
    pub around: String,
    /// The current waypoint, for clicks on things the tree says nothing about.
    pub intent: String,
    /// A password field is on screen, so a Tab inside typed text may land in it.
    pub password_near: bool,
    /// What was typed into this window so far, as the gate saw it. `None`: nothing it saw.
    pub typed_here: Option<String>,
    /// What the box of a window that [takes commands](Self::takes_commands) shows now.
    pub shows: Option<String>,
    /// The program that was picked last in this file manager, for the "Open" of its menu.
    pub picked: Option<String>,
}

impl Context {
    pub fn new(app: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            app: app.into().to_lowercase(),
            title: title.into(),
            ..Self::default()
        }
    }

    fn known(&self) -> bool {
        !self.app.is_empty()
    }

    pub(crate) fn app_in(&self, list: &[&str]) -> bool {
        list.contains(&self.app.as_str())
    }

    /// The page's host, without `www.`.
    fn host(&self) -> Option<&str> {
        let url = self.page.as_deref()?;
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        let host = rest.split(['/', '?', '#']).next()?;
        let host = host.rsplit('@').next()?;
        let host = host.split(':').next()?;
        let host = host.strip_prefix("www.").unwrap_or(host);
        (!host.is_empty()).then_some(host)
    }

    fn host_in(&self, list: &[&str]) -> bool {
        self.host().is_some_and(|h| {
            let h = h.to_ascii_lowercase();
            list.iter()
                .any(|l| h == *l || h.strip_suffix(l).is_some_and(|sub| sub.ends_with('.')))
        })
    }

    /// The deny-list entry the page in front matches.
    fn denied_page(&self) -> Option<&'static str> {
        let url = self.page.as_deref()?.to_ascii_lowercase();
        DENY_PAGES.iter().copied().find(|p| {
            if p.contains(['/', ':']) {
                url.starts_with(p)
            } else {
                self.host_in(&[p])
            }
        })
    }

    /// A short name for the app, for questions: the web page's host, else the last part of the
    /// title, else the executable without `.exe`.
    pub fn app_name(&self) -> String {
        if self.app_in(BROWSERS)
            && let Some(h) = self.host().filter(|h| h.contains('.') && h.len() <= 40)
        {
            return h.to_string();
        }
        if let Some(last) = self.title.rsplit(" - ").next()
            && !last.trim().is_empty()
            && last.len() <= 40
        {
            return last.trim().to_string();
        }
        let stem = self.app.trim_end_matches(".exe");
        if stem.is_empty() {
            "this window".into()
        } else {
            stem.to_string()
        }
    }
}

/// The rules' verdict on one action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub class: RiskClass,
    /// Why, in a few words, for the review card and the flight log.
    pub why: String,
    /// Wingmode will not do this at all (a denied app).
    pub refuse: bool,
    /// What is typed is a password or a code, whatever class the action has: it is neither
    /// shown nor written down.
    pub secret: bool,
    /// The command this would run, with a NUL for each part nobody saw typed.
    pub command: Option<String>,
}

impl Assessment {
    pub(crate) fn safe() -> Self {
        Self {
            class: RiskClass::Safe,
            why: String::new(),
            refuse: false,
            secret: false,
            command: None,
        }
    }

    pub(crate) fn of(class: RiskClass, why: impl Into<String>) -> Self {
        Self {
            class,
            why: why.into(),
            ..Self::safe()
        }
    }

    pub(crate) fn command(line: &str, why: impl Into<String>) -> Self {
        Self {
            command: Some(line.to_string()),
            ..Self::of(RiskClass::Run, why)
        }
    }

    fn secret(why: impl Into<String>) -> Self {
        Self {
            secret: true,
            ..Self::of(RiskClass::Secret, why)
        }
    }

    /// As a secret: what was meant for a place Wingmode keeps out of is not written down.
    fn refused(why: impl Into<String>) -> Self {
        Self {
            refuse: true,
            ..Self::secret(why)
        }
    }

    fn is_safe(&self) -> bool {
        self.class == RiskClass::Safe
    }

    fn max(self, other: Self) -> Self {
        let secret = self.secret || other.secret;
        let top = if other.refuse || (!self.refuse && other.class > self.class) {
            other
        } else {
            self
        };
        Self { secret, ..top }
    }
}

// ---------- matching names ----------

/// Lowercase, without hidden characters, with plain apostrophes.
pub(crate) fn norm(s: &str) -> String {
    wingmode_core::strip_format_chars(s)
        .trim()
        .to_lowercase()
        .replace(['\u{2019}', '\u{2018}'], "'")
}

/// Scripts written without spaces: a word's end cannot be told from the next character.
fn unspaced(w: &str) -> bool {
    w.chars().any(|c| {
        matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}')
    })
}

fn ends_word(rest: &str) -> bool {
    rest.chars().next().is_none_or(|c| !c.is_alphanumeric())
}

/// Whether `name` starts with one of `words` as a whole word or phrase, past any icon or
/// symbol in front of it.
pub(crate) fn names(name: &str, words: &[&'static str]) -> Option<&'static str> {
    let n = norm(name);
    let n = n.trim_start_matches(|c: char| !c.is_alphanumeric());
    words.iter().copied().find(|w| {
        n.strip_prefix(w)
            .is_some_and(|rest| unspaced(w) || ends_word(rest))
    })
}

/// Whether the whole of `name` is one of `words`.
fn is_exactly(name: &str, words: &[&'static str]) -> Option<&'static str> {
    let n = norm(name);
    let n = n.trim_matches(|c: char| !c.is_alphanumeric());
    words.iter().copied().find(|w| *w == n)
}

/// Whether `text` has one of `words` anywhere, as whole words; `delet*` matches the start of
/// a word.
pub(crate) fn mentions(text: &str, words: &[&'static str]) -> Option<&'static str> {
    let t = norm(text);
    words.iter().copied().find(|w| {
        let (stem, open) = match w.strip_suffix('*') {
            Some(s) => (s, true),
            None => (*w, false),
        };
        t.match_indices(stem).any(|(i, _)| {
            unspaced(stem)
                || (t[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric())
                    && (open || ends_word(&t[i + stem.len()..])))
        })
    })
}

fn denied_word(s: &str) -> Option<&'static str> {
    let s = norm(s);
    DENY_WORDS.iter().copied().find(|w| s.contains(w))
}

/// Whether this app or window title is on the built-in deny list. Its window is kept out of
/// screenshots and its title out of the window list.
pub fn is_denied(app: &str, title: &str) -> bool {
    DENY_APPS.contains(&app.to_lowercase().as_str()) || denied_word(title).is_some()
}

/// Whether the web page at `url` is a password vault or a browser's own password page.
pub fn page_is_denied(url: &str) -> bool {
    Context {
        page: Some(url.to_string()),
        ..Context::default()
    }
    .denied_page()
    .is_some()
}

/// Whether a button called `name` ("OK", "Yes", "Next") says nothing about what it does, so
/// the words around it have to.
pub fn is_plain_answer(name: &str) -> bool {
    names(name, CONFIRM_WORDS).is_some()
}

// ---------- pressing things ----------

fn quoted(e: &Element) -> String {
    let mut n: String = e.name.chars().take(60).collect();
    if n.len() < e.name.len() {
        n.push('…');
    }
    n
}

/// What a plain "Yes" or "OK" agrees to, read from the words around it.
fn agreeing_to(e: &Element, ctx: &Context) -> Assessment {
    let text = format!("{}\n{}", e.name, ctx.around);
    let checks: [(&[&str], RiskClass, &str); 4] = [
        (DELETE_CONTEXT, RiskClass::Delete, "deletes or overwrites"),
        (PAY_CONTEXT, RiskClass::Pay, "pays"),
        (RUN_CONTEXT, RiskClass::Run, "installs or accepts terms"),
        (SEND_CONTEXT, RiskClass::Send, "sends or publishes"),
    ];
    for (words, class, verb) in checks {
        if let Some(w) = mentions(&text, words) {
            let w = w.trim_end_matches('*');
            return Assessment::of(
                class,
                format!("\"{}\" here {verb} (the text says \"{w}\")", quoted(e)),
            );
        }
    }
    if ctx.host_in(MONEY_HOSTS) {
        return Assessment::of(
            RiskClass::Pay,
            format!("\"{}\" on a bank or payment page", quoted(e)),
        );
    }
    if ctx.around.trim().is_empty() {
        return Assessment::of(
            RiskClass::Run,
            format!("Wingmode cannot read what \"{}\" agrees to here", quoted(e)),
        );
    }
    Assessment::safe()
}

/// What activating `e` does: a click on it, or Enter or Space while it has the keyboard.
fn press(e: &Element, ctx: &Context) -> Assessment {
    if !e.is_field() {
        if ctx.is_run_dialog() {
            return match names(&e.name, RUN_DIALOG_ASIDE) {
                Some(_) => Assessment::safe(),
                None => commands::run_dialog(ctx, Written::default()),
            };
        }
        if ctx.app_in(LAUNCHERS) {
            let r = commands::launcher_item(e, ctx);
            if !r.is_safe() {
                return r;
            }
        }
        if ctx.app_in(FILE_MANAGERS)
            && e.kind() == Kind::Acts
            && let Some(r) = opens_from_menu(e, ctx).or_else(|| commands::go_button(e, ctx))
        {
            return r;
        }
    }
    let find: fn(&str, &[&'static str]) -> Option<&'static str> = match e.kind() {
        Kind::Acts => names,
        // A long label is a sentence, not a button.
        Kind::Label if e.name.chars().count() <= 40 => names,
        Kind::Picks => is_exactly,
        Kind::Ticks => {
            return match names(&e.name, AGREE_WORDS) {
                Some(_) => Assessment::of(RiskClass::Run, "ticking this accepts terms"),
                None => Assessment::safe(),
            };
        }
        Kind::Label | Kind::Field => return Assessment::safe(),
    };
    let checks: [(&[&str], RiskClass, &str); 5] = [
        (DELETE_WORDS, RiskClass::Delete, "deletes"),
        (PAY_WORDS, RiskClass::Pay, "pays or buys"),
        (RUN_WORDS, RiskClass::Run, "runs, installs or allows"),
        (AGREE_WORDS, RiskClass::Run, "accepts terms"),
        (SEND_WORDS, RiskClass::Send, "sends"),
    ];
    for (words, class, verb) in checks {
        if let Some(w) = find(&e.name, words) {
            return Assessment::of(class, format!("\"{}\" {verb} (matched \"{w}\")", quoted(e)));
        }
    }
    if ctx.app == "explorer.exe" && find(&e.name, &["format"]).is_some() {
        return Assessment::of(RiskClass::Delete, "formatting erases the drive");
    }
    if ctx.host_in(SOCIAL_HOSTS)
        && e.role != "link"
        && let Some(w) = find(&e.name, REPLY_WORDS)
    {
        return Assessment::of(
            RiskClass::Send,
            format!("\"{}\" publishes here (matched \"{w}\")", quoted(e)),
        );
    }
    if e.kind() != Kind::Picks && names(&e.name, CONFIRM_WORDS).is_some() {
        return agreeing_to(e, ctx);
    }
    Assessment::safe()
}

/// "Open" in the menu of a program that was picked just before.
fn opens_from_menu(e: &Element, ctx: &Context) -> Option<Assessment> {
    let program = ctx.picked.as_deref()?;
    names(&e.name, OPEN_WORDS)?;
    Some(Assessment::of(
        RiskClass::Run,
        format!("opening \"{program}\" runs it"),
    ))
}

/// A click where the tree shows nothing.
fn press_blind(ctx: &Context) -> Assessment {
    if ctx.is_run_dialog() {
        return commands::run_dialog(ctx, Written::default());
    }
    if ctx.app_in(LAUNCHERS) {
        let r = commands::launcher_item(&Element::default(), ctx);
        if !r.is_safe() {
            return r;
        }
    }
    intended(ctx)
}

/// What the current waypoint says the next blind click or key is for.
fn intended(ctx: &Context) -> Assessment {
    let checks: [(&[&str], RiskClass); 4] = [
        (DELETE_INTENT, RiskClass::Delete),
        (PAY_INTENT, RiskClass::Pay),
        (RUN_INTENT, RiskClass::Run),
        (SEND_INTENT, RiskClass::Send),
    ];
    for (words, class) in checks {
        if names(&ctx.intent, words).is_some() {
            return Assessment::of(
                class,
                format!(
                    "Wingmode cannot read this control, and the step is \"{}\"",
                    ctx.intent.trim()
                ),
            );
        }
    }
    Assessment::safe()
}

// ---------- Enter ----------

/// What pressing Enter (or typing a newline) does here. `at` is the field a `type` line
/// names; otherwise the element with the keyboard decides.
fn enter_here(ctx: &Context, at: Option<&Element>, w: Written<'_>) -> Assessment {
    let on = at.or(ctx.focused.as_ref());
    if commands::in_terminal(ctx, on) || commands::may_be_terminal(ctx, on, w) {
        return commands::enter_in_terminal(ctx, w);
    }
    let on_button = on.filter(|e| matches!(e.kind(), Kind::Acts | Kind::Picks));
    if ctx.is_run_dialog() {
        return match on_button {
            Some(e) => press(e, ctx),
            None => commands::run_dialog(ctx, w),
        };
    }
    if ctx.app_in(LAUNCHERS) {
        return match on_button {
            Some(e) => press(e, ctx),
            None => commands::launcher(ctx, w),
        };
    }
    let Some(e) = on else {
        return enter_blind(ctx);
    };
    if (e.is_field() || e.kind() == Kind::Label)
        && norm(&e.name).starts_with("console prompt")
        && ctx.app_in(BROWSERS)
    {
        return Assessment::of(RiskClass::Run, "Enter runs code in the page");
    }
    if ctx.app_in(FILE_MANAGERS) {
        if e.is_field() {
            let r = commands::address_bar(ctx, e, w);
            if !r.is_safe() {
                return r;
            }
        }
        if e.kind() == Kind::Picks && commands::is_program(e, ctx) {
            return Assessment::of(RiskClass::Run, format!("opening \"{}\" runs it", quoted(e)));
        }
    }
    if !e.is_field() && e.kind() != Kind::Label {
        return press(e, ctx);
    }
    if e.searches() {
        return Assessment::safe();
    }
    let browser = ctx.app_in(BROWSERS);
    if browser && !e.in_page {
        // The address bar and the rest of the browser's own controls.
        return Assessment::safe();
    }
    if ctx.app_in(MESSENGERS) || (browser && ctx.host_in(CHAT_HOSTS)) {
        return Assessment::of(RiskClass::Send, "Enter sends the message");
    }
    if ctx.app_in(MAIL_APPS) || (browser && ctx.host_in(MAIL_HOSTS)) {
        return Assessment::safe();
    }
    if browser && ctx.host_in(MONEY_HOSTS) {
        return Assessment::of(RiskClass::Pay, "Enter on a bank or payment page");
    }
    if e.is_field() && e.name_has(MESSAGE_STEMS) {
        return Assessment::of(
            RiskClass::Send,
            format!("Enter may send what is in \"{}\"", quoted(e)),
        );
    }
    if browser && e.role == "edit" && !e.is_password && !ctx.host_in(EDITOR_HOSTS) {
        return Assessment::of(RiskClass::Send, "Enter may submit this form");
    }
    if ctx.known() {
        Assessment::safe()
    } else {
        unknown_window()
    }
}

fn unknown_window() -> Assessment {
    Assessment::of(
        RiskClass::Send,
        "Enter in an unknown window may send or submit",
    )
}

/// Enter when nothing says what has the keyboard.
fn enter_blind(ctx: &Context) -> Assessment {
    if !ctx.known() {
        return unknown_window();
    }
    if ctx.app_in(MESSENGERS) || ctx.host_in(CHAT_HOSTS) {
        return Assessment::of(RiskClass::Send, "Enter sends the message");
    }
    if ctx.app_in(BROWSERS) && !ctx.host_in(EDITOR_HOSTS) && !ctx.host_in(MAIL_HOSTS) {
        return Assessment::of(
            RiskClass::Send,
            "Enter may submit something: Wingmode cannot tell which field has the keyboard",
        );
    }
    intended(ctx)
}

// ---------- keys ----------

fn chord(c: &Chord, ctx: &Context) -> Assessment {
    let shift = c.has(Modifier::Shift);
    let ctrl = c.has(Modifier::Ctrl);
    let alt = c.has(Modifier::Alt);
    let win = c.has(Modifier::Win);
    let sends = ctx.app_in(MESSENGERS) || ctx.app_in(MAIL_APPS);
    if commands::in_terminal(ctx, ctx.focused.as_ref()) {
        match c.key {
            Key::Char('v') if ctrl => return commands::paste_in_terminal(),
            Key::Insert if shift => return commands::paste_in_terminal(),
            // To a terminal these are Enter.
            Key::Char('m' | 'j') if ctrl && !shift && !alt => {
                return commands::enter_in_terminal(ctx, Written::default());
            }
            _ => {}
        }
    }
    match c.key {
        Key::Delete if shift && !ctrl => {
            Assessment::of(RiskClass::Delete, "Shift+Delete skips the Recycle Bin")
        }
        Key::Delete if ctrl && shift => {
            Assessment::of(RiskClass::Delete, "Ctrl+Shift+Delete clears browsing data")
        }
        Key::Delete if ctx.app_in(FILE_MANAGERS) && !in_text(ctx) => {
            Assessment::of(RiskClass::Delete, "Delete removes the selected files")
        }
        Key::Char('d') if ctrl && !shift && !alt && ctx.app_in(FILE_MANAGERS) => {
            Assessment::of(RiskClass::Delete, "Ctrl+D removes the selected files")
        }
        Key::F(8) if matches!(ctx.app.as_str(), "totalcmd.exe" | "totalcmd64.exe") => {
            Assessment::of(RiskClass::Delete, "F8 removes the selected files")
        }
        Key::Delete if !ctx.known() => Assessment::of(
            RiskClass::Delete,
            "Delete in an unknown window may remove files",
        ),
        Key::Enter if ctrl && sends => Assessment::of(RiskClass::Send, "Ctrl+Enter sends"),
        Key::Enter if ctrl && ctx.app_in(BROWSERS) => {
            let own = ctx.focused.as_ref().is_some_and(|e| !e.in_page);
            if own || ctx.host_in(EDITOR_HOSTS) {
                Assessment::safe()
            } else {
                Assessment::of(RiskClass::Send, "Ctrl+Enter sends")
            }
        }
        Key::Enter if shift && !ctrl && !alt && breaks_line(ctx) => Assessment::safe(),
        Key::Enter if ctrl && shift && ctx.takes_commands() => Assessment::of(
            RiskClass::Run,
            "Ctrl+Shift+Enter starts it as administrator",
        ),
        Key::Enter if !alt => enter_here(ctx, None, Written::default()),
        Key::Space if !ctrl && !alt && !win => match &ctx.focused {
            Some(e) if !e.is_field() && e.kind() != Kind::Picks => press(e, ctx),
            _ => Assessment::safe(),
        },
        Key::Char('s') if alt && sends => {
            Assessment::of(RiskClass::Send, "Alt+S sends the message")
        }
        // "Y" or Alt+Y answers a dialog whose button has the keyboard.
        Key::Char(k) if !ctrl && !win => match &ctx.focused {
            Some(e) if e.kind() == Kind::Acts && matches!(k, 'y' | 't' | 'j' | 's' | 'o') => {
                if ctx.is_run_dialog() {
                    commands::run_dialog(ctx, Written::default())
                } else {
                    agreeing_to(e, ctx)
                }
            }
            _ => Assessment::safe(),
        },
        _ => Assessment::safe(),
    }
}

/// The keyboard is in a text field, such as a file's name while renaming it.
fn in_text(ctx: &Context) -> bool {
    ctx.focused.as_ref().is_some_and(|e| e.role == "edit")
}

/// Whether Shift+Enter is a new line here: in a message, a letter, a document. In a plain
/// field of a form it does what Enter does.
fn breaks_line(ctx: &Context) -> bool {
    let writes = ctx.app_in(MESSENGERS)
        || ctx.app_in(MAIL_APPS)
        || (ctx.app_in(BROWSERS)
            && (ctx.host_in(CHAT_HOSTS) || ctx.host_in(MAIL_HOSTS) || ctx.host_in(EDITOR_HOSTS)));
    match &ctx.focused {
        None => writes,
        Some(e) => match e.kind() {
            Kind::Label => writes,
            Kind::Field => writes || e.role == "document" || e.name_has(MESSAGE_STEMS),
            _ => false,
        },
    }
}

/// Longest address `open` follows without asking. Text read from the screen could be carried
/// out of the computer inside a longer one.
const MAX_PLAIN_URL: usize = 220;

/// Starting an app by its Start menu name, or opening a web address.
fn open(what: &str) -> Assessment {
    let w = norm(what);
    if let Some(d) = denied_word(&w) {
        return Assessment::refused(format!("Wingmode does not act in {d}"));
    }
    if w.starts_with("https://") || w.starts_with("http://") {
        if page_is_denied(&w) {
            return Assessment::refused("Wingmode does not open password pages");
        }
        return if w.chars().count() > MAX_PLAIN_URL {
            Assessment::of(
                RiskClass::Send,
                "this address carries a lot of text with it",
            )
        } else {
            Assessment::safe()
        };
    }
    // Only installed apps by name: no files, no other schemes, no arguments.
    if w.contains(['\\', '/', ':', '|', '"', '%']) {
        return Assessment::refused("open takes an app's name or an https address");
    }
    if RISKY_RUN_NAMES.contains(&w.trim_end_matches(".exe")) {
        return Assessment::of(RiskClass::Run, format!("\"{w}\" can run commands"));
    }
    if names(&w, DELETE_WORDS).is_some() {
        return Assessment::of(RiskClass::Delete, format!("\"{w}\" removes something"));
    }
    Assessment::safe()
}

// ---------- the verdict ----------

/// Classifies one action. Non-input actions are always safe.
pub fn classify(a: &Action, ctx: &Context) -> Assessment {
    // Moving on to another window is how the pilot leaves a denied one.
    if let Action::Focus(q) = a {
        return match denied_word(q) {
            Some(w) => Assessment::refused(format!("Wingmode does not act in {w}")),
            None => Assessment::safe(),
        };
    }
    if let Action::Open(what) = a {
        return open(what);
    }
    if ctx.app_in(OWN_APPS) {
        return Assessment::refused("Wingmode does not act in its own window");
    }
    if ctx.app_in(DENY_APPS) {
        return Assessment::refused(format!("Wingmode does not act in {}", ctx.app_name()));
    }
    if let Some(w) = denied_word(&ctx.title) {
        return Assessment::refused(format!("Wingmode does not act in {w}"));
    }
    if let Some(p) = ctx.denied_page() {
        // Going somewhere else through the address bar is fine; acting on the page is not.
        let own = |e: &Option<Element>| e.as_ref().is_some_and(|e| !e.in_page);
        let leaves = match a {
            Action::Key(c) => {
                own(&ctx.focused)
                    || matches!(c.key, Key::Char('l' | 't' | 'w') if c.has(Modifier::Ctrl))
            }
            Action::Type { target: None, .. } => own(&ctx.focused),
            _ => own(&ctx.element),
        };
        if !leaves {
            return Assessment::refused(format!("Wingmode does not act on {p}"));
        }
    }
    let element = ctx.element.as_ref();
    match a {
        Action::Key(c) => chord(c, ctx),
        Action::Type { target, text } => {
            let field = if target.is_some() {
                element
            } else {
                ctx.focused.as_ref()
            };
            let mut r = Assessment::safe();
            if field.is_some_and(Element::is_secret) {
                r = Assessment::secret("this is a password or code field");
            } else if text.contains('\t') && ctx.password_near {
                r = Assessment::secret("the Tab in this text may move into a password field");
            }
            if text.contains(['\n', '\r']) {
                let typed = text.trim_end_matches(['\n', '\r']);
                let w = Written {
                    line: Some(ctx.typed_here.as_deref().unwrap_or(typed)),
                    then: match target {
                        _ if typed.is_empty() => Then::AsItStands,
                        Some(Target::Element(_)) => Then::Instead,
                        _ => Then::Behind(typed),
                    },
                };
                r = r.max(enter_here(ctx, target.and(element), w));
            }
            r
        }
        Action::Click { button, .. } if *button != MouseButton::Left && ctx.app_in(TERMINALS) => {
            commands::paste_in_terminal()
        }
        // A right click opens a menu; choosing from it is its own click.
        Action::Click {
            button: MouseButton::Right,
            ..
        } => Assessment::safe(),
        Action::Click { target, count, .. } => match element {
            Some(e) => {
                let opens = *count > 1
                    && ctx.app_in(FILE_MANAGERS)
                    && e.kind() != Kind::Acts
                    && commands::is_program(e, ctx);
                if opens {
                    return Assessment::of(
                        RiskClass::Run,
                        format!("opening \"{}\" runs it", quoted(e)),
                    );
                }
                let r = press(e, ctx);
                // A pane or a canvas with no name says nothing about what is drawn there.
                if r.class == RiskClass::Safe
                    && matches!(target, Target::Pixel(_))
                    && e.kind() == Kind::Label
                    && e.name.trim().is_empty()
                {
                    return press_blind(ctx);
                }
                r
            }
            None => press_blind(ctx),
        },
        Action::Drag { .. } => match element.and_then(|e| names(&e.name, BIN_WORDS)) {
            Some(w) => Assessment::of(RiskClass::Delete, format!("this drops it into \"{w}\"")),
            None => Assessment::safe(),
        },
        _ => Assessment::safe(),
    }
}

#[cfg(test)]
#[path = "risk_tests.rs"]
mod tests;
