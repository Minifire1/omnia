# OMNIA user guide

OMNIA 1.1 is a workspace for talking with AI models and keeping notes, on your own Windows PC.
It works offline with local models. A cloud model (Anthropic Claude) is optional, and nothing is
ever sent to it without you seeing and allowing that exact request.

## Install

1. Install [Ollama](https://ollama.com/download) and one model, for example run
   `ollama pull qwen3:8b` in a terminal. The README lists [which model suits your PC](../README.md#try-it).
2. Download the `.msi` from the newest release on the
   [Releases page](https://github.com/Minifire1/omnia/releases) and run it. The installer is not
   code-signed, so SmartScreen warns you: choose **More info**, then **Run anyway**.
3. Open **OMNIA** from the Start menu. The first start shows a welcome page that checks Ollama
   and lets you pick light, dark or system colours. **Start using OMNIA** opens the app.

Installing a newer version over an older one keeps your data.

## Getting around

| Keys | Does |
| --- | --- |
| `Ctrl+1`, `Ctrl+2`, `Ctrl+3` | Chat, Notes, Settings |
| `Ctrl+K` | Search notes from anywhere |
| `Ctrl+N` | New conversation (in Chat) or new note (in Notes) |
| `Ctrl+F` | Find text in the open conversation; `Enter` / `Shift+Enter` next / previous, `Esc` closes |
| `Ctrl+S` | Save the note now (it also saves on its own) |
| `Enter`, `Shift+Enter` | Send the message, new line |
| `Esc` in the message box | Stop the reply (same as **Stop generating**) |
| `Enter`, `Esc` while editing a message | Send it again, cancel the edit |
| `Ctrl +`, `Ctrl −`, `Ctrl 0` | Make everything larger, smaller, normal size |

## Chat

Pick a model from the list above the message box and type. Replies stream in; **Stop generating**
(or `Esc`) stops one and keeps what was written so far. Conversations are kept on the left; they
can be searched, renamed (**Rename** above the conversation) and deleted (deleting asks).

A new conversation is first named after your message. When the first reply from a local model is
done, that model writes a short title for it, which replaces the name unless you already renamed
the conversation. Conversations with Claude keep the name from your message: a title is never
worth a cloud request.

`Ctrl+F` finds text in the open conversation, in your messages and the replies. Matches are
marked, the bar says "2 of 5", and `Enter` / `Shift+Enter` move between them.

The first reply after a model starts can take a while: Ollama loads the model into memory
first. While nothing has arrived yet, the reply shows **Waiting for the model** with a timer, and
says so after 10 seconds. The next replies come quickly, as long as the model stays loaded
(Ollama unloads it after 5 idle minutes by default).

Under each message:

- **Copy** puts the text on the clipboard: your message as typed, a reply as Markdown.
- **Edit** on one of your messages lets you change it and send it again. The new text gets a new
  reply, and every message after the one you edited is removed. Notes attached to it go again.
- **Regenerate** on the last reply writes it again with the conversation's model. The old reply
  is replaced; what a Claude reply cost still counts against your cap.
- **Continue** appears when a reply stopped at the length limit ("Cut off at the reply length
  limit"). The model picks up where it stopped and the text is added to the same reply.

**Reply length** (Settings → Chat) sets how long replies should be, for every model:

| Setting | What models are asked | Longest reply |
| --- | --- | --- |
| Short | to answer in a few sentences | about 4,000 tokens on this PC, 8,000 with Claude |
| Normal (default) | nothing: the model decides | Ollama's own limit on this PC, 16,000 with Claude |
| Long | for full, detailed answers | Ollama's own limit on this PC, 32,000 with Claude |

The limit counts a model's reasoning too. A longer limit raises the most a Claude reply can cost,
which the consent screen shows before you allow it.

**Claude (optional).** In Settings → Cloud models, paste an Anthropic API key and set a monthly
cap. The key is kept in Windows Credential Manager. Claude models then appear in the model list.
Before each message to Claude, OMNIA shows the full request, what it may cost and what is left of
your cap; you can leave earlier messages out. Nothing is sent until you choose **Allow once**.
Regenerate, Edit and Continue ask the same way when the conversation uses Claude.

## Notes

Notes are Markdown. Type `#` for a heading, `-` for a list, `**bold**`, and so on, or switch to
the Markdown view in the toolbar. Notes save on their own a second after you stop typing. Folders
can be nested. **History** shows earlier versions; restoring one keeps the current text as a
version too. **Move to trash** can be undone; deleting from the trash asks first. A note, a folder
or all notes can be exported as `.md` files.

## Notes and chat together

- **Attach note** under the message box picks notes to send with the next message (up to 10).
  On a note, **Ask in chat** starts a new conversation with it attached.
- The model receives each note's full text before your message. The message keeps the version
  that was sent, listed under it as "Notes sent with this message"; editing the note later does
  not change the conversation.
- With Claude, the attached notes are shown in full on the consent screen before anything is sent.
- **Save as note** under a finished reply turns it into a new note, titled after the conversation.

## Permissions and the audit log

Actions that cannot be undone or that move data (deleting, exporting, sending to a cloud model)
ask first: **Allow once**, **Always allow** where offered, or **Deny**. Settings → Permissions
lists standing grants and lets you revoke them. Settings → Audit log shows every decision, can
verify that nothing in it was changed, and can export it as CSV. It records which item was
affected (by id), never the text of messages or notes.

## Your data

Everything is in `%LOCALAPPDATA%\OMNIA`: `omnia.db` (the database), `index.db` (the search index,
rebuilt when missing), `logs\` and `exports\`.

**Export everything** (Settings → Your data) writes one ZIP to `exports\` with a copy of the
database, every note as Markdown, every conversation as a Markdown transcript, the audit log as
CSV, and a `manifest.json` listing each file with its hash. Your API key is never included.

To restore from an export: close OMNIA, copy `omnia.db` from the ZIP into
`%LOCALAPPDATA%\OMNIA` (replacing the one there) and start OMNIA again.

Uninstalling leaves the data folder; delete it by hand for a clean slate.

## When something goes wrong

Settings → Diagnostics → **Run checks** checks the database, the search index, the audit log and
Ollama, and lists how much is stored. **Save report with logs** writes a ZIP you can attach to a
bug report on GitHub. It holds versions, counts and states, never message or note text, titles or
keys, and your Windows user folder is shown as `%USERPROFILE%`.

Common fixes:

- *Ollama is not running:* start Ollama, then **Check again** in Settings → Local models.
- *A model is missing:* `ollama pull <name>` in a terminal.
- *Replies take minutes to start:* OMNIA asks Ollama for a context that fits the conversation
  (8,000 to 32,000 tokens), so Ollama's own **Context length** setting does not slow it down. If
  every first reply is still slow, the model may be too large for your graphics card: try a
  smaller one, or check `ollama ps` while it answers (the PROCESSOR column should say 100% GPU).
- *Search misses a note:* Settings → Notes → **Rebuild search index**.
