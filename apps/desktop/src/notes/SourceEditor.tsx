import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useEffect, useRef } from "react";

interface Props {
  initial: string;
  onChange: (text: string) => void;
}

/** Markdown marks in the design's own colours: muted syntax, ink for words. */
const highlight = HighlightStyle.define([
  { tag: tags.heading, fontWeight: "600", color: "var(--ink-strong)" },
  { tag: tags.strong, fontWeight: "600" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: [tags.processingInstruction, tags.meta, tags.punctuation], color: "var(--ink-muted)" },
  { tag: [tags.link, tags.url], color: "var(--ink-muted)", textDecoration: "underline" },
  { tag: tags.monospace, fontFamily: "var(--font-mono)" },
]);

/**
 * The note's Markdown as plain text (decision D3: CodeMirror for source
 * views). What is typed here is saved exactly as written.
 */
export function SourceEditor({ initial, onChange }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const changed = useRef(onChange);

  useEffect(() => {
    changed.current = onChange;
  }, [onChange]);

  useEffect(() => {
    if (!host.current) return;
    const view = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: initial,
        extensions: [
          history(),
          keymap.of([...defaultKeymap, ...historyKeymap]),
          markdown(),
          syntaxHighlighting(highlight),
          EditorView.lineWrapping,
          EditorView.contentAttributes.of({ "aria-label": "Note Markdown source", spellcheck: "true" }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) changed.current(update.state.doc.toString());
          }),
        ],
      }),
    });
    view.focus();
    return () => {
      view.destroy();
    };
    // The editor owns its text once created; `initial` is only the start.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return <div className="note-source" ref={host} />;
}
