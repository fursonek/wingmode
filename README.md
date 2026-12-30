<p align="center">
  <img src="brand/readme/banner.svg" width="100%" alt="Wingmode. Let it fly.">
</p>

<p align="center">
  <strong>Say what to do, and Wingmode does it on your PC.</strong><br>
  It reads the screen, moves the mouse and keyboard, and asks you before anything permanent.
</p>

<p align="center">
  <a href="#get-started">Get started</a> &nbsp;&nbsp;
  <a href="#it-asks-first">Safety</a> &nbsp;&nbsp;
  <a href="#how-it-compares">Compared</a> &nbsp;&nbsp;
  <a href="#your-model-your-key">Models</a> &nbsp;&nbsp;
  <a href="#what-leaves-your-computer">Privacy</a> &nbsp;&nbsp;
  <a href="#for-other-agents">MCP</a> &nbsp;&nbsp;
  <a href="ARCHITECTURE.md">How it works</a>
</p>

Wingmode is a free, open-source agent for the Windows desktop, and an open alternative to OpenAI
Skydive. It works with the model you choose, on your own key or on your own computer. There is no
account and no telemetry. It is a native program written in Rust, with no browser engine inside.

![You say "Send Ana the March report". Wingmode's cursor drags the file into a new email and fills it in, then stops and asks. You press Send, and it is done.](brand/readme/flight.gif)

<p align="center"><sub>The black Island at the top is the real one. The desktop under it is drawn for this film.</sub></p>

## Get started

1. Download the installer from [the latest release](../../releases/latest) and run it. It installs
   for you alone and needs no administrator rights. There is also a zip that runs from any folder.
2. Pick a model and paste a key, or choose **Local** and use
   [Ollama](https://ollama.com), LM Studio or
   [another server](#a-model-on-your-own-computer).
3. Press <kbd>Ctrl</kbd> <kbd>Space</kbd> in any app and say what to do, or hold it while you
   talk. To type instead, point at the Island and pick the keyboard.

You need 64-bit Windows 10 or 11. The first releases are not signed yet, so Windows shows
a blue SmartScreen warning: **More info**, then **Run anyway**. Each release lists checksums if you
want to compare your file first.

Until you switch the Island to **Live**, every task is a preview: it plans the first step, shows
it and touches nothing.

**Things to try**

- "Open Notepad and write a shopping list for pancakes"
- "Rename the screenshots on my desktop by date"
- "Read this page and draft a reply, do not send it"
- "Turn on dark mode"

## It asks first

![The Island asks: Delete these 12 files from Invoices? Presses Shift+Delete, File Explorer. Two buttons: Delete for good, and Not now.](brand/readme/hold.png)

Sending, paying, deleting for good, running commands and typing into password fields all wait for
your own click or key press. These rules are code, not a request to the model:

- **Only your hands can say yes.** Wingmode checks for a press on a real device after the question
  appeared. A model, a web page, a voice from a video or another program cannot make one.
- **The card says what the yes does.** The line on top is Wingmode's own and names the exact click
  or keys, whatever the model wrote in the question.
- **<kbd>Esc</kbd> twice takes the controls back**, anywhere, at any moment.
- **Touching the mouse or keyboard pauses it.** It lets go and asks whether to go on. Only your
  own click or key press says yes, and it looks at the screen again before it does anything.
- **Some things stay closed.** Password managers and everything on your own list are never read or
  touched, and are blacked out before a screenshot leaves the PC. You can also keep a task inside
  one app.
- **It is all written down** on your computer: every action, and who approved it.

A rule can only judge one step at a time, and models do make mistakes. [SECURITY.md](SECURITY.md)
says what Wingmode does not protect you from.

## How it compares

Wingmode next to the best-known open agents of its kind, and next to OpenAI's own. Bold is what
only Wingmode does, of these five.

| | Wingmode | [Freefall](https://github.com/walidboulanouar/freefall) | [Opensky](https://github.com/saadkamal/opensky) | [DeskDive](https://github.com/lymvista/DeskDive) | [Skydive](https://openai.com/index/meet-skydive/) |
|---|---|---|---|---|---|
| **Apps it never reads** | **Password managers and your own list, blacked out** | Your list on a Mac. On Windows, can be kept to one app | No list, but can be kept to one window | None documented | None documented |
| **What the model gets** | **The list of controls, and a screenshot when it helps** | A screenshot every step, and controls | Screenshots, and button names if you allow it | Screenshots | Live video of the whole desktop |
| **On Windows** | **Native app** | Terminal preview that acts in one app | Electron app | Terminal app | Part of the ChatGPT app |
| **MCP** | **Server and client** | Server | None | Server | None documented |
| **To send, pay or delete** | Only your own click or key, always | Asks first, can be switched off | A click or key to pay or delete, a voice can send, can be switched off | Only your own click | Asks and pauses for a few seconds |
| **Your speech becomes text** | On your PC | At a service or on your PC | On your PC | At a service or your own server | At OpenAI |
| **Download** | 17 MB, voice 466 MB more | 30 MB | 179 MB with voice | 6 MB | The ChatGPT app |
| **Model** | Any, or local | Any, or local | Any, or local | Any, or local | OpenAI's |
| **Runs on** | Windows | macOS, previews for Windows and Linux | macOS, Windows, Linux | macOS, Windows, Linux | macOS, Windows |
| **Price** | Free | Free | Free | Free | ChatGPT Pro or Business Premium |

**Where the others are ahead.** Opensky and DeskDive run on macOS and Linux too. Opensky's Windows
installer is signed, and it can replay a saved workflow. DeskDive is the smallest download. Skydive
watches the screen as video, so it follows things that move, which Wingmode sees only when it looks
again.

<sub>Taken from each project's own documentation, code and releases on 22 December 2026: Freefall
0.3.0, Opensky 0.9.10, DeskDive 0.4.2. They were not run side by side. If something here is out of
date, open an issue.</sub>

## Your model, your key

![The Model page of the settings: Claude, OpenAI, Gemini, OpenRouter or Local, a stored key, and three models with their prices.](brand/readme/settings.png)

| Service | Models offered | Price per million tokens, in and out |
|---|---|---|
| Claude | Haiku 5.5, Sonnet 5.6, Opus 5.6 | from $0.10 and $0.50 |
| Claude plan | The newest Haiku, Sonnet and Opus | nothing extra: it counts against your plan |
| OpenAI | GPT-6 Luna, GPT-6.1 Terra, GPT-6.2 Sol | from $0.10 and $0.50 |
| Gemini | 3.5 Flash-Lite, 3.8 Flash, 4 Hydrogen | from $0.30 and $2.50 |
| OpenRouter | Any model that can see pictures | the service's own |
| Local | Any OpenAI-compatible server, such as Ollama or LM Studio | nothing |

You can type the id of any other model too. The Island shows what each task has cost, and you can
set an amount at which it stops. On Claude Haiku 5.5 a step costs a few hundredths of a cent.

### Your Claude subscription

Pick **Claude plan** on the Model page, or run `wingmode config set provider claude-code`. No API
key is needed. You need [Claude Code](https://claude.com/claude-code) from its Windows installer,
signed in to your plan: `claude auth login`.

Wingmode starts that `claude` with no tools, writes the question to it and reads the answer. It
never sees your sign-in, and it refuses to go on if Claude Code would use an API key. Steps count
against the limits of your plan. The cost limit of a flight does not apply, the step limit does.

### A model on your own computer

Start the server, then pick **Local** on the Model page. Wingmode finds Ollama, LM Studio and
anything on port 8080 by itself and offers to use it. For any other address, type it in.

| Server | Its address | Before you start |
|---|---|---|
| [Ollama](https://ollama.com) | `http://localhost:11434/v1` | `ollama pull qwen3-vl:8b` |
| LM Studio | `http://127.0.0.1:1234/v1` | Load a model that sees pictures and start its server |
| [Strata](https://github.com/Niko1221/Strata) | `http://127.0.0.1:8080/v1` | Run `strata launch`, pick a model that reads pictures and leave Pictures on |
| [PolyStrata](https://github.com/simplexai-labs/PolyStrata) | `http://127.0.0.1:8080/v1` | Say yes to "Images?" in its setup |

Wingmode shows the model your screen, so one that only reads text does not work; the Model page
marks those. How a model is compressed is up to the server and makes no difference to Wingmode. If
a large model answers too slowly, give it more time on the Flight page, under **Advanced**.

Strata and PolyStrata are supported from their documentation and code. Nobody has reported a
flight on them yet, so tell us how yours goes.

Keys are kept in Windows Credential Manager, never in a file. **Local only** in the settings
refuses every model that is not on your computer or your network.

## What leaves your computer

| | |
|---|---|
| Your voice | Nothing. Speech is recognised and spoken on your processor |
| Your request, the controls of the window in front, screenshots | Go to the model service you picked, while a task runs. With a local model they stay |
| History, settings, keys | Stay on your PC |
| Telemetry | There is none |

`wingmode doctor --privacy` prints this for your own setup, with every address and every file.

Voice is a separate download of 466 MB, made when you ask for it: NVIDIA's Parakeet TDT 0.6B v3
(CC BY 4.0), which understands 25 languages. Speaking the answers uses George from Kokoro
(Apache 2.0, English, 334 MB), Supertonic 3 by Supertone (OpenRAIL-M, 129 MB) or a voice that
Windows has. "Hey Wingmode" is heard by a 17 MB model from k2-fsa (Apache 2.0).

## Speed

Nearly all of a step is the wait for the model. This is what Wingmode adds to it:

| | |
|---|---|
| From letting go of the keys to your words as text, on your processor | 0.1 s |
| From the request to the question on its way to the model | 0.06 s with the controls, 0.1 s with a picture |
| From the model's first line to the mouse | under 0.001 s |
| "Scroll down" and the like, which need no model | 0.06 s |
| While it waits for you | 5 MB of memory and no measurable work |

Half of the runs were faster than this, on a Ryzen 7 9800X3D with Windows 11.
[The full report](benchmarks/2026-12-22.md) also says which of its own targets Wingmode misses.
`wingmode bench all --online` measures your computer with your model.

## For other agents

Wingmode can lend its eyes and hands to an agent you already use, behind the same rules. You let
it in on your screen first, and every risky step still waits for you.

```powershell
wingmode mcp setup claude-code     # or codex, cursor, claude-desktop, vscode
```

It works the other way round too: add an MCP server, and your spoken tasks can use its tools.

```powershell
wingmode mcp add memory -- npx -y @modelcontextprotocol/server-memory
```

## In the terminal

The installer puts `wingmode` on your path. It shares its settings and history with the app.

```powershell
wingmode doctor                          # is this computer ready, and what leaves it
wingmode fly "open Notepad"              # plan the first step, touch nothing
wingmode fly "open Notepad" --live       # do it
wingmode fly "tidy this sheet" --live --only Excel --budget 0.05
wingmode log show --last                 # what it did, and who approved what
```

## Not there yet

- **Windows only.** The core builds and is tested on Linux as well, but the parts that see and act
  are written for Windows. macOS and Linux are planned.
- **Unsigned.** There is no certificate and no automatic update yet.
- **No score on a public benchmark** such as OSWorld, so there is no number here for how often a
  task succeeds.
- **Weak ground:** games, remote desktops, and apps that run as administrator, where Windows does
  not let Wingmode press anything.

## Build it

```powershell
git clone <this repository>
cd wingmode
cargo run --release -p wingmode-app
```

You need the Visual Studio Build Tools with the C++ workload. Rust installs the right version by
itself. [CONTRIBUTING.md](CONTRIBUTING.md) has the rest, and
[ARCHITECTURE.md](ARCHITECTURE.md) is a tour of the code. Good first changes: a word the
safety rules miss in your language, or an app whose buttons are not read well.

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you like. The name and the mark have
[a few rules of their own](TRADEMARKS.md).
