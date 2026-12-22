# Changelog

Wingmode follows [semantic versioning](https://semver.org). Until 1.0 a minor version may change
settings or the command line; the notes say when it does.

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
