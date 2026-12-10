import type { Grant } from "../api/client";

/** A short title for an action, such as "Delete a conversation". */
export function actionTitle(action: string): string {
  switch (action) {
    case "conversation.delete":
      return "Delete a conversation";
    case "data.export":
      return "Export data";
    case "provider.send":
      return "Send to a model";
    case "settings.write":
      return "Change a setting";
    case "permission.revoke":
      return "Revoke a permission";
    case "permission.grant":
      return "Grant a permission";
    case "credential.write":
      return "Change a provider key";
    case "provider.check":
      return "Check a provider key";
    case "spend_cap.raise":
      return "Raise the spending cap";
    case "note.write":
      return "Write a note";
    case "note.delete":
      return "Delete a note";
    case "folder.delete":
      return "Delete a notes folder";
    case "note.share":
      return "Send a note to a model";
    default:
      return action;
  }
}

export function subjectLabel(subject: string): string {
  return subject === "assistant" ? "Assistant" : subject === "user" ? "You" : subject;
}

/** What a standing grant applies to, in words. */
export function grantTarget(grant: Grant): string {
  const where = grant.scope === "conversation" ? " in one conversation" : "";
  if (grant.resource === "*") return `Any ${grant.action.split(".")[0] ?? "resource"}${where}`;
  return `${grant.resource}${where}`;
}

/** An ISO time as local date and time, to the second. */
export function localTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}
