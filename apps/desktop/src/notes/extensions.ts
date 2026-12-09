import type { Editor } from "@tiptap/core";
import { Markdown } from "@tiptap/markdown";
import { Placeholder } from "@tiptap/extensions";
import StarterKit from "@tiptap/starter-kit";

/**
 * The note editor's schema: Tiptap's built-in StarterKit nodes and marks,
 * read from and written back to Markdown. Links never open on click, so the
 * webview cannot be navigated away from a note.
 */
export function noteExtensions(placeholder = "") {
  return [
    StarterKit.configure({
      link: { openOnClick: false, autolink: true, linkOnPaste: true },
      // Underline has no Markdown form, so it would not survive a save.
      underline: false,
    }),
    Markdown,
    Placeholder.configure({ placeholder }),
  ];
}

/**
 * The editor's text as Markdown, as it is saved. Empty paragraphs at the end
 * (StarterKit's trailing node keeps one after a final heading or code block,
 * so there is always a line to type on) are not part of the note, so trailing
 * blank lines are dropped: a note that ends in a heading saves as it was.
 * The browser types a no-break space where a plain one would collapse (for
 * example right after **bold**); it is an editing artefact, not the user's
 * text, so it is saved as a plain space.
 */
export function noteMarkdown(editor: Editor): string {
  return editor.getMarkdown().replace(/\u00a0/gu, " ").replace(/\s+$/u, "");
}
