import { useEffect, useRef, type ReactNode } from "react";

interface Props {
  label: string;
  title: string;
  /** Moves keyboard focus to the heading when the section opens by shortcut. */
  focusOnMount: boolean;
  children: ReactNode;
}

export function SectionFrame({ label, title, focusOnMount, children }: Props) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (focusOnMount) heading.current?.focus();
  }, [focusOnMount]);

  return (
    <section className="section" aria-labelledby="section-heading">
      <span className="label">{label}</span>
      <h1 id="section-heading" className="section-heading" tabIndex={-1} ref={heading}>
        {title}
      </h1>
      <div className="section-body">{children}</div>
    </section>
  );
}
