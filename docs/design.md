# Design system

Status: **provisional, written in M0.** The visual direction is still open and the owner has not
reviewed it yet. These tokens exist so that the first real screens (M1 chat, M4 notes) are built
on one consistent base. Changing the direction means changing `apps/desktop/src/styles/tokens.css`
and this file, not individual components.

## Direction: a workbench, not a dashboard

OMNIA is a tool people keep open all day to think and write in. The interface should feel like a
well-made desk instrument: calm, dense enough to work in, and clear about state. Three ideas carry
the identity:

1. **Paper and ink.** A warm off-white page (graphite in dark mode) with near-black ink. No pure
   white canvas, no blue-grey SaaS palette.
2. **Rules, not cards.** Structure comes from 1px hairlines and alignment. There are no drop
   shadows, no floating cards and almost no rounded corners (2px on controls only).
3. **One signal colour.** An oxide orange marks the current place and keyboard focus. It is never
   used for decoration, so when it appears it means something.

A monospace voice (Cascadia Mono) is used for machine facts: shortcuts, versions, paths, status.
It separates what the system reports from what a person wrote.

## Tokens

All tokens live in `apps/desktop/src/styles/tokens.css`. Components use only these variables.

### Type

Windows system faces, so nothing is downloaded and the app looks native at every scale:
Segoe UI Variable (text and display) and Cascadia Mono.

| Token          | Size | Use                                         |
| -------------- | ---- | ------------------------------------------- |
| `--text-meta`  | 12px | Shortcuts, status bar, uppercase labels      |
| `--text-small` | 13px | Secondary text, hints, paths                 |
| `--text-body`  | 14px | Default UI text                              |
| `--text-lead`  | 16px | Reading text, empty-state copy, group titles |
| `--text-title` | 20px | Wordmark, large group titles                 |
| `--text-page`  | 26px | Section headings                             |

Weights: 400, 500 (current item), 600 (headings). Line height 1.5 for text, 1.25 for headings.

### Colour

| Role            | Light (paper) | Dark (graphite) | Use                                 |
| --------------- | ------------- | --------------- | ----------------------------------- |
| `surface-frame` | `#ebe8e1`     | `#151514`       | Sidebar, status bar                  |
| `surface-page`  | `#f8f7f3`     | `#1c1c1a`       | Working area                         |
| `surface-raised`| `#ffffff`     | `#262623`       | Inputs                               |
| `ink-strong`    | `#1c1b19`     | `#efebe3`       | Headings, current item               |
| `ink-body`      | `#34322e`     | `#d6d1c7`       | Body text                            |
| `ink-muted`     | `#625e57`     | `#a29d93`       | Labels, hints, metadata              |
| `rule`          | `#d6d2c8`     | `#31302c`       | Hairlines                            |
| `rule-strong`   | `#b3ada1`     | `#4a4843`       | Control borders                      |
| `accent`        | `#b0441a`     | `#ec7a45`       | Current item marker, focus, selection|
| `accent-wash`   | `#f3e2d8`     | `#3a2418`       | Selected segment background          |
| `danger`        | `#a3261c`     | `#f0786c`       | Error marker                         |

Every text colour, and the accent, meets WCAG AA (4.5:1) on every surface it is used on. Checked
with the WCAG contrast formula in M0: the weakest pairs are light `accent` on `accent-wash`
(4.52:1) and light `ink-muted` on `danger-wash` (5.1:1). The M5 accessibility pass re-checks the
rendered screens with a tool.

### Space, lines and shape

- Spacing on a 4px grid: 4, 8, 12, 16, 24, 32, 48 (`--space-1` … `--space-7`).
- Hairline `1px`, marker `2px` (current item bar, selected segment underline, error bar).
- Radius `2px` on controls, `0` on panes.
- Sidebar 216px, status bar 26px, reading width 720px.

### Focus and motion

- Focus ring: 2px solid accent, 2px offset, on `:focus-visible` only. Never removed without a
  replacement.
- Motion is limited to 90ms colour changes on hover. `prefers-reduced-motion` turns it off.

## Patterns in M0

- **Sidebar item:** label on the left, shortcut in mono on the right; the current item gets the
  2px accent bar and the page surface behind it.
- **Section:** uppercase mono label, then the heading, then content groups separated by hairlines.
- **Empty state:** a left rule, one plain paragraph saying what is missing and what it will do,
  and a mono label naming when it arrives. No illustrations.
- **Segmented choice:** radio inputs styled as one bordered strip; the chosen option gets the
  accent wash and a 2px accent underline.
- **Error:** a 2px danger bar on the left of a tinted block with the message, announced with
  `role="alert"`.
- **Status bar:** mono facts only (version, schema, "local only"), never marketing.

## Patterns in M1 (chat)

- **Conversation list:** a second frame-coloured column beside the sidebar. Search field, then
  "New conversation", then titles with a mono date (time today, weekday this week, date before).
  The open conversation gets the same 2px accent bar as the current section; a small accent square
  marks a conversation whose reply is still being written.
- **Transcript as a ledger, not bubbles:** each turn is one row with a mono gutter naming who spoke
  ("YOU" or the model, e.g. "QWEN3:8B") and the text at reading width, rows separated by
  hairlines. Replies use the 16px reading size and render Markdown; code blocks sit on the frame
  surface with a 2px rule on the left.
- **Machine facts under a reply,** in mono: token count and speed, or "stopped". They come from
  Ollama and are never decorative.
- **Reasoning** from thinking models (qwen3) is a collapsed disclosure, "REASONING · 182 words",
  kept apart from the answer and never sent back to the model.
- **Streaming caret:** a static accent block after the last character while a reply is written.
  No blinking, in line with the motion rule.
- **Failed reply:** the error pattern inside the turn, with the explanation from the core, the
  exact command when one helps (`ollama pull <model>`) and Retry.
- **Ollama notice:** when Ollama is missing or has no models, an accent-ruled block above the
  transcript says what is wrong and what to do, with "Check again". Sending is disabled with the
  reason shown where the keyboard hint normally sits.
- **Composer:** a plain bordered text area that grows with its content up to 40% of the window;
  the primary button is the only filled control on screen and turns into Stop while a reply runs.
- **Status bar** adds the Ollama state: "ollama 0.13.0 · 3 models", or "ollama: not running" in the
  danger colour.

## Keyboard

- `Ctrl+1` Chat, `Ctrl+2` Notes, `Ctrl+3` Settings. Jumping by shortcut moves focus to the section
  heading so screen readers announce it.
- Chat: `Ctrl+N` new conversation, `Enter` send, `Shift+Enter` new line, `Esc` in the message box
  stops the reply, `Esc` while renaming cancels.
- Tab order follows reading order: sidebar sections top to bottom, then the page.

## Open questions for the owner

- Is the paper/graphite + oxide direction right for OMNIA, or should it go somewhere else?
- Wordmark and app icon are placeholders (the icon is `apps/desktop/src-tauri/icons/source.svg`).
