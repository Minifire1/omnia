import { memo } from "react";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";

/**
 * Model output rendered as Markdown. Raw HTML is never rendered. Links are
 * shown as text with their address, and images as their description: the
 * webview must not navigate away or load anything from the network.
 */
const components: Components = {
  a: ({ children, href }) => (
    <span className="md-link">
      {children}
      {href && !(typeof children === "string" && children === href) ? <span className="md-link-href mono"> ({href})</span> : null}
    </span>
  ),
  img: ({ alt }) => <span className="md-image mono">[image{alt ? `: ${alt}` : ""}]</span>,
};

export const MessageBody = memo(function MessageBody({ text }: { text: string }) {
  return (
    <div className="md">
      <Markdown remarkPlugins={[remarkGfm]} components={components} skipHtml>
        {text}
      </Markdown>
    </div>
  );
});
