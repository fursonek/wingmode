# How Wingmode works

A tour for people who want to change it, or who want to know what it does to their computer
before they let it.

## One flight, step by step

You press Ctrl+Space and say "open Notepad and write a shopping list".

1. **The words.** The microphone is read only while the Island listens. When you stop
   talking, a speech model on your own processor writes down what you said. No audio leaves the
   computer. Typing the request skips this part.
2. **A request with an obvious answer** ("scroll down", "copy that", "click Save") runs without a
   model at all. A small grammar in English and Polish recognises it. It is only used
   when the safety rules call every part of it harmless.
3. **The look.** For everything else Wingmode reads the window in front as Windows describes
   it to screen readers: a numbered list of buttons, fields and links. That is a few
   milliseconds of work and a little text. A screenshot goes along on the first step, and later
   when the list does not show enough or the model asks for one.
4. **The question.** Your request, the list, the screenshot if there is one and what has
   happened so far go to the model you picked.
5. **The answer** is plain text, one action per line:

   ```text
   wp "Opening Notepad"
   open "Notepad"
   type "Milk\nBread\nEggs"
   done
   ```

   The first line runs as soon as it has arrived, while the model is still writing the next.
6. **The gate.** Each line passes the safety rules. A harmless one runs. One that sends, pays,
   deletes, runs a command or touches a password waits for you.
7. **The hands.** The pointer glides to the button, the keys are pressed, and what was typed is
   read back. If the button has moved since the look, it is found again; if it has gone, the
   rest of the reply is thrown away.
8. **The wait.** Wingmode watches which parts of the screen still change and goes on when they
   stop, instead of sleeping for a fixed time. Then it looks again.

What the model says at the end is the answer: "Saved on the Desktop", or the text you asked for.
The Island shows it, a long one with a way to the rest of it, and the history keeps it whole. The
next flight knows it too, so "now in English" works.

A flight ends when the model says `done`, when you stop it, at the step or spending limit, or
when it goes round in circles: the same step over and over is noticed, the model is warned once,
and then the flight stops.

## Three ways to see

| | What the model gets | When |
|---|---|---|
| Reflex | Nothing: no model is asked | Simple requests |
| Tree | The numbered list of controls | Most steps in ordinary Windows apps |
| Tree and pixels | The list and a screenshot | The first step, and apps whose list is empty or poor |

A click on `e12` goes to that control, wherever it is by then. A click on `@640,360` goes to a
point in the picture. The first is exact, so the model is told to prefer it.

## The safety gate

The rules live in `wingmode-safety`, and the type system enforces them. The part of Wingmode
that moves the mouse takes a `Permit`, and there are two ways to get one:

- the rules say the action is harmless, or
- you approved this one action, and Wingmode saw a real press on a real device after the
  question was on the screen. Presses that a program makes, Wingmode included, carry a mark
  from Windows and do not count.

So a model cannot approve itself, and neither can a web page, a voice from a video or another
program.

The question always comes with what a yes does, in Wingmode's own words: `Clicks "Send" ·
Outlook`. The model may write the question, but not that line, and for a command it is about to run
it may not write the question either.

What the rules look at: the kind of action, the window it goes to (for a click by coordinates,
the one under that point), the address of the web page, the control under the pointer and the one
with the keyboard, and what has been typed so far. The model can add caution by asking to hold. It
cannot take any away.

You can also keep a flight in one app. Then everything else is as closed to it as a password
manager.

Some places are never touched: password managers, Windows' own security prompts, and everything
on your list. Their controls are not read and they are painted over in screenshots, also when they
stand behind the window in front.

**Esc twice** takes the controls back at any moment, and Wingmode lets go of whatever it was
holding down. Any other touch of the mouse or keyboard pauses the flight: a card asks whether to go
on, and a yes plans again from a fresh look.

## The code

```text
apps/wingmode-app        the desktop app: the Island, the window (history, settings), voice
apps/wingmode-cli        the command line: doctor, fly, bench, mcp, log
crates/
  wingmode-core          actions, frames, trees; the traits for screen, input and model
  wingmode-agent         the flight loop (pilot/), requests without a model (reflex),
                         waiting for the screen (settle), the log and the trace
  wingmode-safety        the rules, the gate, the permit, your own limits
  wingmode-models        Claude by key or plan, OpenAI, Gemini, OpenRouter, local servers; prompt; parser
  wingmode-capture       the screen (DXGI, with GDI where that is not available)
  wingmode-a11y          the controls (UI Automation)
  wingmode-input         mouse, keys, clipboard, starting apps, noticing your own presses
  wingmode-overlay       the Island and the brackets round the screen
  wingmode-vision        a frame made small and turned into a JPEG
  wingmode-voice         microphone, speech to text, text to speech
  wingmode-config        settings and keys
  wingmode-flightlog     the log of flights (SQLite)
  wingmode-doctor        the check-up and the list of what leaves the computer
  wingmode-mcp           both sides of the Model Context Protocol
  wingmode-theme         colours and fonts of the brand
```

Only the crates that talk to an operating system know which one it is. `core`, `agent`,
`safety`, `models`, `config`, `vision`, `flightlog` and `theme` build and pass their tests on
Linux too, which is how a port can start.

### The flight loop

`crates/wingmode-agent/src/pilot/`:

- `steps.rs` goes from a look to the model's reply, one step after another.
- `cockpit.rs` takes one action line through the gate to the input, and checks what came of it.
- `seen.rs` remembers what the model was shown, so that its targets can be found again.
- `guard.rs` notices circles.
- `hands.rs` offers the same eyes and hands to a program that plans for itself, over MCP.

The loop works against traits, so its tests fly in a pretend desktop
(`pilot/tests_world.rs`) with a scripted model. Most changes to how Wingmode behaves can be
written and tested there without a screen.

### The app

Everything that happens during a flight is on the Island (`app/island.rs`). The one window
(`app/window.rs`) holds the history, the settings and the first-run welcome. One thread owns it
and draws it with egui on the processor, straight into the window's bitmap (`shell/`). There is
no browser engine and no graphics context, which is why the app waits in about 5 MB of memory.
The Island and the brackets are windows of their own, drawn by `wingmode-overlay`. They are left
out of screenshots.

A flight runs on a second thread (`flight.rs`) that owns the capture, the input and the hooks,
and reports to the window over a channel. Speech has its own thread (`speak.rs`).

## Files on your computer

| | Where |
|---|---|
| Settings | `%APPDATA%\Wingmode\settings.json`, shared by the app and the command line |
| Keys | Windows Credential Manager |
| Flight log | `%LOCALAPPDATA%\Wingmode\flightlog.db` |
| Traces of the last 30 flights | `%LOCALAPPDATA%\Wingmode\traces` |
| Voice models | `%LOCALAPPDATA%\Wingmode\models` |
| App log | `%LOCALAPPDATA%\Wingmode\logs\app.log` |

`wingmode doctor --privacy` prints this list for your own computer, with sizes, and names every
address data is sent to.
