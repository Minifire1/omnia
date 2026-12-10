# OMNIA user guide

OMNIA 1.0 is a workspace for talking with AI models and keeping notes, on your own Windows PC.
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
| `Ctrl+S` | Save the note now (it also saves on its own) |
| `Enter`, `Shift+Enter` | Send the message, new line |
| `Esc` in the message box | Stop the reply |
| `Ctrl +`, `Ctrl −`, `Ctrl 0` | Make everything larger, smaller, normal size |

## Chat

Pick a model from the list above the message box and type. Replies stream in and can be stopped.
Conversations are kept on the left; they can be searched, renamed and deleted (deleting asks).

**Claude (optional).** In Settings → Cloud models, paste an Anthropic API key and set a monthly
cap. The key is kept in Windows Credential Manager. Claude models then appear in the model list.
Before each message to Claude, OMNIA shows the full request, what it may cost and what is left of
your cap; you can leave earlier messages out. Nothing is sent until you choose **Allow once**.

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
- *Search misses a note:* Settings → Notes → **Rebuild search index**.
