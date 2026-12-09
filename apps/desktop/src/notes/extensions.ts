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
