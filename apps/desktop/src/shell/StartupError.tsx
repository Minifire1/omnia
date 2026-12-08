import type { UiError } from "../api/client";

const TITLES: Partial<Record<UiError["code"], string>> = {
  schema_too_new: "This data was saved by a newer OMNIA",
  data_folder: "OMNIA can't use its data folder",
};

export function StartupError({ error }: { error: UiError }) {
  return (
    <main className="fatal" aria-labelledby="fatal-heading">
      <span className="label">Startup stopped</span>
      <h1 id="fatal-heading" className="section-heading">
        {TITLES[error.code] ?? "OMNIA couldn't start"}
      </h1>
      <p className="fatal-message" role="alert">
        {error.message}
      </p>
      <p className="fatal-code mono">error code: {error.code}</p>
    </main>
  );
}
