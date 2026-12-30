# Changelog

Wingmode follows [semantic versioning](https://semver.org). Until 1.0 a minor version may change
settings or the command line; the notes say when it does.

## Unreleased

**Models**
- Claude plan: fly on a Claude subscription through the Claude Code signed in on this computer,
  without an API key. On the command line it is `claude-code`.

**Safety**
- Touching the mouse or keyboard pauses a flight. It goes on only after your own yes.

**Voice**
- Parakeet downloads again: its archive was replaced on the server.
- George, a British voice that sounds more like a person (Kokoro, English only, 334 MB). Pick him
  in Settings, Voice.
- Hands-free: say "Hey Wingmode" and your task, without a key. Off until you switch it on in
  Settings, Voice. What you said shows for two seconds before it starts, so Esc can cancel it.
  It also cuts off an answer being read out.
- Esc cancels listening from any app, also while you hold Ctrl+Space. Before, it went to the app
  you were in.

## 0.2.0

**Models**
- Local finds the servers that run on this computer, not only Ollama, and offers to use them. This
  covers Strata and PolyStrata.
- Wingmode asks a local server which model it really runs and goes by that name. Before, a name
  that did not match could send clicks to the wrong place.
- Mistral Large 4, Mistral 5, Ornith and Tiel are taken to point in thousandths of the picture, not
  in pixels.
- Models that only read text are marked.
- Messages about a local server no longer tell you to use `ollama pull` when it is not Ollama, and
  a slow answer is no longer called a missing connection.

**Settings**
- Animations: as in Windows, on or off.
- Advanced, on the Flight page: the exact number of steps, the exact cost, and how long to wait for
  the model. On the command line the new names are `animations` and `model-wait`.

**The Island**
- It moves in step with the monitor, at up to 144 pictures a second. It used to be held to about 60,
  and to 8 while it rested. Asleep it still draws nothing.

## 0.1.0

The first release, for Windows 10 and 11.

**Flying**
- Say or type a task. Wingmode reads the controls of the window in front, adds a screenshot
  where that helps, and moves the mouse and keyboard.
- Actions run while the model is still writing the rest of its reply.
- Simple requests such as "scroll down" or "click Save" need no model. English and Polish.
- A preview flight plans one step and touches nothing. It is the default until you switch
  to **Live**.
- Ask for a text, such as a draft or a summary, and the Island shows it to read and copy.
- Flights that go round in circles, reach the step limit or cost more than your limit stop by
  themselves.

**Models**
- Claude, OpenAI, Gemini and OpenRouter with your own key, or a local server such as Ollama
  or LM Studio. Prices are shown, and so is what a flight has cost.
- **Local only** refuses every model that is not on your computer or your network.

**Safety**
- Sending, paying, deleting, running commands and typing into password fields wait for a real
  click or key press. Nothing else can approve them: not the model, not a page, not a voice.
- The question says what a yes does, in Wingmode's words and not the model's. A command is shown
  as it is, also when it was typed in pieces.
- The rules follow the window a click really lands in, not only the one in front, and look once
  more at what is under the pointer before it presses.
- A yes is for the window and the page it was asked about, and for nothing else.
- Fields for passwords, PINs, codes and card numbers are hidden from the model.
- A flight can be kept in one app.
- Password managers and your own never-touch list are not read and are blacked out in
  screenshots.
- Esc twice takes the controls back.
- The history on your computer says what was done, what came of it and who approved it.

**Voice**
- Speech is recognised and spoken on your computer. The models are downloaded when you ask for
  them.

**Other programs**
- `wingmode mcp serve` lets Claude Code, Codex, Cursor, Claude Desktop or VS Code use your PC,
  behind the same rules.
- Flights can use the tools of MCP servers you add.

**Command line**
- `wingmode doctor` checks the computer and lists everything that leaves it.
- `wingmode bench` measures Wingmode on your own computer.
