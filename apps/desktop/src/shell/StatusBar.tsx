import type { AppInfo } from "../api/client";

export function StatusBar({ info }: { info: AppInfo | undefined }) {
  return (
    <footer className="statusbar mono" aria-label="Status">
      {info ? (
        <>
          <span>OMNIA {info.appVersion}</span>
          <span className="statusbar-sep" aria-hidden="true" />
          <span>schema {info.schemaVersion}</span>
          <span className="statusbar-sep" aria-hidden="true" />
          <span>local only</span>
        </>
      ) : (
        <span>Opening workspace…</span>
      )}
    </footer>
  );
}
