# Contributing

Wingmode is one Rust workspace. You need Windows 10 or 11, Rust (the version in
`rust-toolchain.toml` installs itself) and the Visual Studio Build Tools with the C++ workload.

```powershell
cargo run -p wingmode-app                       # the desktop app
cargo run -p wingmode-cli -- doctor             # is this computer ready
cargo run -p wingmode-cli -- fly "scroll down"  # plan one step, touch nothing
```

The first build downloads the speech library (about 200 MB). Optimised dependencies make a
debug build fast enough to fly with; a release build takes about ten minutes.

## Where things are

[ARCHITECTURE.md](ARCHITECTURE.md) is a tour. In short:

| Crate | Does |
|---|---|
| `wingmode-core` | The words everything shares: actions, frames, trees, and the traits for screen, input and model |
| `wingmode-agent` | The flight loop, and the requests that need no model |
| `wingmode-safety` | What waits for the person, and what is never touched |
| `wingmode-models` | Claude, OpenAI, Gemini, OpenRouter and local servers; the prompt; the action parser |
| `wingmode-capture`, `-a11y`, `-input`, `-overlay` | Windows itself: the screen, the controls, mouse and keys, the drawing on top |
| `wingmode-vision`, `-voice`, `-theme` | Pictures for the model, speech, colours and fonts |
| `wingmode-config`, `-flightlog`, `-doctor` | Settings and keys, the log, the check-up |
| `wingmode-mcp` | Both sides of the Model Context Protocol |
| `apps/wingmode-app`, `apps/wingmode-cli` | The desktop app and the command line |

## Rules of the code

- **`unsafe` only in the four Windows crates**, the app's window code and the speech library's
  wrapper, each block with a `// SAFETY:` comment that says why it holds.
- **Nothing reaches the mouse or keyboard without a permit** from `wingmode-safety`. If a change
  needs a way around the gate, it is the wrong change.
- **The person can always take over.** Anything that waits must notice Esc twice.
- Say what a thing is for in one or two lines of comment; leave out what the code says itself.
- Text people read follows [brand/README.md](brand/README.md): short, exact, calm, no
  exclamation marks. The name is written Wingmode.

## Before you open a pull request

```powershell
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Some tests need a real desktop and are left out by default. If you touched the screen, the
controls or the input, run them too, on a computer where nothing is open that matters:

```powershell
cargo test -p wingmode-capture -- --ignored
cargo test -p wingmode-a11y -- --ignored
cargo test -p wingmode-input -- --ignored
```

To look at the app without flying, start it with a made-up state. `--monitor N` puts it on
another screen, and it takes neither the focus nor the shortcut:

```powershell
cargo run -p wingmode-app -- --demo hold --monitor 1
```

A change that should make something faster comes with numbers from `wingmode bench` before and
after.

## Pull requests written with an AI

They are welcome if you have run the result yourself, on a real desktop where that applies, and
say so. You answer for the change as if you had typed it. Unread, mass-produced pull requests
are closed without a review.

## Licence

Your contribution is licensed as the rest: MIT or Apache-2.0, at the user's choice.
