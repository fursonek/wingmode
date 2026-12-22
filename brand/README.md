# The Wingmode brand

Wingmode is a fully open-source agent that watches the screen and flies the mouse and keyboard from a spoken or typed task. The brand is a **flight deck at night**: a black sky, HUD readouts, one high-vis volt signal, and a logo of two cursors in formation. You lead; Wingmode flies wing.

Load `tokens.css` (it declares the fonts from `fonts/`) and `components/bundle.css`. Components are plain HTML and CSS with `wm-` classes; there is no JavaScript bundle. Night (`dark`) is the primary theme: start every surface and graphic there; Day (`light`) is for people who ask for it.

## The idea

- **Formation.** The mark is two darts in echelon: the white lead is you, the volt wingman is Wingmode, flying right behind and covering your six. Use that picture in words too: "your wingman for the desktop".
- **One signal.** Volt is the colour of high-vis wingsuits and of HUD symbology. In the product it means exactly one thing: Wingmode has control. Everything else stays black, white and grey so that one colour can say it.
- **Flight path.** What Wingmode does is a route of waypoints (WP 01, WP 02…) joined by a dotted `ice` line. The same path appears in the flight log, on screen while it flies, and in brand graphics.
- **HUD, not sci-fi.** Corner brackets, a 40px dot grid, mono readouts in uppercase. No glowing grids, scanlines, glitch effects, robots or neon gradients.

## Name

- Write **Wingmode**: one word, capital W, in prose, UI and docs. Never "WingMode", "Wing Mode" or "wing-mode".
- **WINGMODE** in uppercase appears only as the wordmark in the logo files. Identifiers are lowercase: `wingmode`.
- Never put "Skydive" or "OpenAI" in the name, logo, icon or a heading; Skydive is OpenAI's product name. State the relation only where people search for it, in plain words: the repository description, the README's first paragraph and the topics.
- Headline: **LET IT FLY.** Descriptor: **The open-source agent that flies your desktop.** Story line: **Your wingman for the desktop.**

## Voice

Wingmode talks like a good wingman on the radio: short, exact, calm. It says what it is about to do, does it, then says what it did.

- Sentence case in the product, including buttons and titles. Uppercase belongs only to display type (`display-xl`, `display`, `display-sm`, `eyebrow`) and HUD captions (`hud`).
- No exclamation marks and no emoji anywhere.
- The handover calls are fixed, word for word: **Wingmode has control**, **You have control**, **Holding · your OK**.
- Name real things and exact numbers: apps, files, folders, counts. Waypoints are numbered WP 01, WP 02.
- Before anything that leaves the computer or can't be undone, hold and ask one question with the count and the object: "Send this email to 3 people?", "Delete 12 files for good?".
- Aviation words are seasoning, not a costume: "holding", "waypoint", "take the controls" are in; "roger", "Mayday" and "ten-four" are out.

| Write | Not |
|---|---|
| Wingmode has control | AI is now operating your computer! |
| WP 03 · Renaming 6 of 14 by date | Working on your files… |
| Delete 12 files | OK |
| Tell Wingmode what to do | Ask me anything ✨ |
| LET IT FLY. | Unlock the power of AI automation |

## Colour

- Ground everything in `surface-100`; raise panels onto `surface-200`; sunken fills and the current row use `surface-300`.
- Text is `ink`; secondary text and readouts `ink-muted`.
- `signal` (volt at night, black with volt text by day) fills only: the "Wingmode has control" badge, the listening mic and the website's one CTA (`wm-btn--signal`). Its text is `on-signal`.
- Raw `volt` is for the logo and brand graphics on dark grounds. On Day grounds, volt as text or line becomes `volt-text`.
- `ice` is the second state, "You have control", and the flight path. Lines and links on surfaces use `ice-text`.
- `danger` only for permanent actions, always with a word. There is no green "success": finished waypoints are simply done, shown with an `ice-text` pin.
- Borders a person must find use `line-strong`; dividers and the HUD dot grid use `line`.
- Focus: a `stroke-focus` ring in `focus`, offset 2px, on every interactive element.
- No gradients in the product. Brand graphics may use one soft volt glow (`shadow-glow`) behind the mark, nothing else.

## Type

- Three faces, all OFL and shipped as files: **Archivo Expanded** (ExtraBold 800, SemiBold 600) for display, **Archivo** for text, **Geist Mono** for readouts.
- `display-xl` holds one uppercase line per page or graphic; the last word may be `volt` (at night) or `volt-text` (by day): "LET IT **FLY.**"
- `display` for section heroes and social cards, `display-sm` for small headers, `eyebrow` above display lines. All uppercase.
- In the app: `title`, `heading`, `body`, `body-sm`, `label`, in sentence case.
- `readout` for waypoints, coordinates, timestamps, shortcuts and paths; `hud` (uppercase, 0.12em tracking) for badges and overlines.

## Space, shape, depth

- 4px base: `space-1` 4 to `space-8` 64. The HUD grid and bracket insets use `space-7` (40px).
- Corners: `radius-md` for buttons and inputs, `radius-lg` for cards, `radius-pill` for the badge, command bar and mic. The app icon tile is 58/256 of its side.
- Only the command bar and the review card float (`shadow-float`), because they sit over a live desktop. Everything else is flat with `line` hairlines.

## Logo

- Files are in `assets/Logos/`. The mark is two darts in echelon with a knockout gap; the wordmark is WINGMODE in Archivo Expanded ExtraBold, converted to outlines.
- At night use `wingmode-lockup-dark.svg` or `wingmode-mark.svg` (white lead, volt wingman). By day use `wingmode-lockup-light.svg` or `wingmode-mark-ink.svg`, all black: volt never sits on a light ground.
- Where the volt must appear on a light page, use the app icon (`wingmode-app-icon.svg`), which carries its own black tile.
- Clear space: the height of one dart on every side. Minimum sizes: the mark 16px, the lockup 120px wide.
- Don't rotate or mirror the mark (it flies up-left, like a pointer), swap the colours of the two darts, close the gap between them, outline it, or set the wordmark in another face.

## Brand graphics

- Night ground, the 40px dot grid in `line`, volt corner brackets inset `space-7`, a dotted `ice` flight path with numbered waypoints in `readout`, and the formation at the end of the path. `wingmode-social.svg` is the reference layout.
- Headline in `display-xl` uppercase, left-aligned, at most three words a line.
- No photos of people, robots, brains, sparkles or circuit boards.

## Iconography

- Lucide icons (ISC licence), 1.75 stroke, 20px in controls and 16px in lists, coloured with `currentColor`. A chosen default, not inherited from an earlier brand.
- The formation is also Wingmode's cursor on screen. The dart is not a general-purpose icon.

## Motion

- Snappy and mechanical, like instruments: 120–160ms ease-out. Brackets scale in from 1.04 over 120ms; the badge dot blinks in steps while Wingmode has control; the waveform follows the voice.
- Nothing else loops. With reduced motion on, nothing moves on its own and the brackets simply appear.
