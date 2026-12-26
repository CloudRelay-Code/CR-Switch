import { useId } from "react";
import { SessionMarkdown } from "@/components/sessions/reader/SessionMarkdown";
import { useCopy } from "@/lib/api/relayConsole";
import { USER_GUIDE_URL } from "@/lib/crSwitch";
import { useGuide } from "./guide";

export default function Documentation() {
  const c = useCopy();
  const id = useId();
  const guide = useGuide();
  const contents = c("本页目录", "On this page");
  const heading = (index: number) => `${id}-section-${index}`;
  function jumpTo(index: number) {
    const target = document.getElementById(heading(index));
    target?.focus({ preventScroll: true });
    target?.scrollIntoView?.({ block: "start" });
  }
  return (
    <article className="conn-guide" aria-labelledby={id}>
      <nav className="conn-guide-index" aria-label={contents}>
        <strong>{contents}</strong>
        <select
          aria-label={contents}
          value=""
          onChange={(event) => jumpTo(Number(event.target.value))}
        >
          <option value="" disabled>
            {contents}
          </option>
          {guide.sections.map(({ title }, i) => (
            <option key={heading(i)} value={i}>
              {title}
            </option>
          ))}
        </select>
        {guide.sections.map(({ title }, i) => (
          <button
            type="button"
            key={heading(i)}
            aria-controls={heading(i)}
            onClick={() => jumpTo(i)}
          >
            {title}
          </button>
        ))}
      </nav>
      <div className="conn-guide-text">
        <h2 id={id}>
          {guide.title === "CR-Switch"
            ? c("CR-Switch 使用指南", "CR-Switch user guide")
            : guide.title}
        </h2>
        <p>{guide.introduction}</p>
        {guide.sections.map(({ title, body }, i) => (
          <section key={heading(i)} aria-labelledby={heading(i)}>
            <h3 id={heading(i)} tabIndex={-1}>
              {title}
            </h3>
            <SessionMarkdown content={body} webBaseUrl={USER_GUIDE_URL} />
          </section>
        ))}
      </div>
    </article>
  );
}
