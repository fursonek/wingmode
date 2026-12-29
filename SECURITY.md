# Security

Wingmode moves the mouse and presses keys on a real desktop, so a flaw in it matters. Thank
you for looking.

## Report a problem

Open an issue. Say what you did, what happened and which version (`wingmode --version`). Issues
are public, so leave out keys, names and private text. A page, document or message that makes
Wingmode act without the person's OK is always worth a report.

Only the latest release gets fixes.

## What Wingmode defends against

**A page or a message that gives orders.** Text on the screen reaches the model, so somebody
else's text can try to steer it. No model resists that every time, and Wingmode does not count
on it. The rules that matter are in code, outside the model's reach:

- Sending, paying, deleting, running commands and typing into password fields wait for the
  person's own click or key press. The input layer only accepts an approval made from a real
  press of a physical device after the question was on screen. The model, a page, a voice or
  another program cannot make one. The card says what the yes will do in Wingmode's own words, so
  a model that was talked into a friendly question cannot hide the click behind it.
- The rules are about the window an action really goes to. A click by coordinates is judged by the
  window under that point, not by the one in front.
- A command is judged however it is sent off: typed in one piece or in several, pasted into a
  terminal, started from the Run dialog, the Start menu, Explorer's or the browser's address bar,
  or with a key that runs code in an editor. The card shows the command itself. When Wingmode did
  not see all of it typed, it asks and says so.
- A yes is for the control, the window and the page it was asked about. When something else is
  there by the time the mouse arrives, nothing is pressed and Wingmode looks again.
- Password managers and the apps, windows and sites on the never-touch list are not acted in,
  their controls are not read, and they are blacked out before a screenshot leaves the PC. That
  holds for a listed site in a browser window behind the one in front, too. While you have sites
  on your list, a page whose address cannot be read counts as one of them.
- Fields for a password, a PIN, a code or a card number are hidden from the model and blacked out
  in screenshots. What is typed into them is not shown on the card and not written to the log or
  the trace.
- There is no built-in shell. Tools of MCP servers wait for an OK until the person lets one run
  by itself.

**Losing the controls.** Esc twice stops Wingmode, and it lets go of every key and button it
holds. Any other use of the mouse or keyboard pauses it until the person says to go on; the first
second after they start a task or answer a card does not count. An overlay shows who has control.

**A stolen key.** Keys are kept in the Windows Credential Manager, not in a file. Each service
has its own, so a key is never sent to another service. `wingmode doctor` prints where data
goes.

## What it does not defend against

- **Safe-looking steps that add up to harm.** The rules judge one action at a time by the words
  on the button and the kind of action. A button that deletes and says "Continue" may pass.
  Turn on **Ask before every action** where that matters.
- **A secret in the task itself.** What you say or type to Wingmode goes to the model and into the
  history as you said it. Let it fill in the form and type the password yourself.
- **Notifications.** Windows draws them itself, so a message from an app on your list can show in
  one, and in a screenshot taken at that moment. Do Not Disturb keeps them away.
- **A program that already runs as you.** It can read the screen and the settings without
  Wingmode.
- **The model service.** What a flight shows the model is subject to that service's terms. Use
  a local model to keep everything on the computer.
- **An MCP server you add.** It is a program with your rights.
