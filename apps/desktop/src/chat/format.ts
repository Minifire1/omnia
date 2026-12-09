import type { Message } from "../api/client";

/** "14:02" today, "Mon" this week, "12 Nov" this year, "12 Nov 2025" before. */
export function shortDate(iso: string, now: Date = new Date()): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  const sameDay = date.toDateString() === now.toDateString();
  if (sameDay) return date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  const days = (now.getTime() - date.getTime()) / 86_400_000;
  if (days < 6) return date.toLocaleDateString("en-GB", { weekday: "short" });
  if (date.getFullYear() === now.getFullYear()) {
    return date.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  }
  return date.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

/** "5.2 GB" */
export function fileSize(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${Math.round(bytes / 1e6)} MB`;
  return `${Math.round(bytes / 1e3)} kB`;
}

export function wordCount(text: string): number {
  const trimmed = text.trim();
  return trimmed ? trimmed.split(/\s+/).length : 0;
}

/** The machine facts shown under a finished reply, e.g. "412 tokens · 38.2 tok/s". */
export function replyFacts(message: Message): string[] {
  if (message.usage) return usageFacts(message);
  const facts: string[] = [];
  if (message.evalCount !== null) facts.push(`${message.evalCount} tokens`);
  if (message.evalCount !== null && message.evalDurationMs) {
    facts.push(`${((message.evalCount * 1000) / message.evalDurationMs).toFixed(1)} tok/s`);
  }
  return facts;
}

/** A cost in billionths of a dollar, as "$0.42", or "$0.0034" below a cent. */
export function usd(nano: number): string {
  const dollars = nano / 1e9;
  if (nano === 0 || Math.abs(nano) >= 1e7) return `$${dollars.toFixed(2)}`;
  return `$${dollars.toFixed(4)}`;
}

/** "1,234" */
export function count(n: number): string {
  return n.toLocaleString("en-US");
}

/** What a cloud reply used, e.g. "1,200 in · 300 out · $0.0084". */
export function usageFacts(message: Message): string[] {
  const usage = message.usage;
  if (!usage) return [];
  return [
    `${count(usage.inputTokens)} in`,
    `${count(usage.outputTokens)} out`,
    `${usd(usage.costNanoUsd)}${usage.estimated ? " (estimate)" : ""}`,
  ];
}
