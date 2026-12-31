import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { type Key, useApp } from "./app-state";
import { labels, readChord } from "./chord";

export function Group({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section className="group">
      {title && <h2>{title}</h2>}
      <div className="group-box">{children}</div>
    </section>
  );
}

interface RowProps {
  label: Key;
  help?: Key;
  /** Setting name, to show its error here. */
  name?: string;
  stacked?: boolean;
  children: (ids: { id: string; "aria-describedby": string }) => ReactNode;
}

export function Row({ label, help, name, stacked, children }: RowProps) {
  const { t, state } = useApp();
  const id = useId();
  const error = name && state.errors[name];
  return (
    <div className={stacked ? "row stacked" : "row"}>
      <div className="row-text">
        <label htmlFor={id}>{t(label)}</label>
        <div id={`${id}-help`}>
          {help && <p className="muted">{t(help)}</p>}
          {error && (
            <p className="error" role="alert">
              {t(error)}
            </p>
          )}
        </div>
      </div>
      {children({ id, "aria-describedby": `${id}-help` })}
    </div>
  );
}

type Base = Omit<RowProps, "children" | "stacked">;

export function SwitchRow(
  props: Base & { checked: boolean; disabled?: boolean; onChange: (on: boolean) => void },
) {
  return (
    <Row {...props}>
      {(ids) => (
        <input
          {...ids}
          type="checkbox"
          role="switch"
          className="switch"
          checked={props.checked}
          disabled={props.disabled}
          onChange={(e) => props.onChange(e.target.checked)}
        />
      )}
    </Row>
  );
}

export function SelectRow<T extends string>(
  props: Base & { value: T; options: [T, string][]; onChange: (value: T) => void },
) {
  return (
    <Row {...props}>
      {(ids) => (
        <span className="select">
          <select {...ids} value={props.value} onChange={(e) => props.onChange(e.target.value as T)}>
            {props.options.map(([value, text]) => (
              <option key={value} value={value}>
                {text}
              </option>
            ))}
          </select>
        </span>
      )}
    </Row>
  );
}

export function NumberRow(
  props: Base & { value: number; min: number; max: number; onChange: (value: number) => void },
) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null) return;
    // Rust checks the limits; it only needs a whole number it can read.
    const n = Math.min(Math.max(Math.round(Number(draft)) || 0, 0), 1e6);
    setDraft(null);
    if (n !== props.value) props.onChange(n);
  };
  return (
    <Row {...props}>
      {(ids) => (
        <input
          {...ids}
          type="number"
          dir="ltr"
          className="input number"
          min={props.min}
          max={props.max}
          value={draft ?? props.value}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => e.key === "Enter" && commit()}
        />
      )}
    </Row>
  );
}

export function ShortcutRow(
  props: Base & { value: string | null; optional?: boolean; onChange: (keys: string | null) => void },
) {
  const { t, state } = useApp();
  const [recording, setRecording] = useState(false);
  // Pausing and resuming must reach Rust in order.
  const paused = useRef<Promise<unknown> | null>(null);

  const start = () => {
    if (paused.current) return;
    paused.current = invoke("record_hotkeys", { on: true });
    setRecording(true);
  };
  const stop = async () => {
    const pause = paused.current;
    if (!pause) return;
    paused.current = null;
    setRecording(false);
    await pause;
    await invoke("record_hotkeys", { on: false });
  };
  useEffect(() => () => void stop(), []);

  return (
    <Row {...props} help={recording ? (props.optional ? "shortcuts.recordHelpClear" : "shortcuts.recordHelp") : props.help}>
      {(ids) => (
        <button
          {...ids}
          type="button"
          className={recording ? "input shortcut recording" : "input shortcut"}
          onClick={(e) => {
            e.currentTarget.focus();
            start();
          }}
          onBlur={stop}
          onKeyDown={async (e) => {
            if (!recording) return;
            const keys = readChord(e.nativeEvent);
            if (keys === "leave") return;
            e.preventDefault();
            if (keys === null || (keys === "clear" && !props.optional)) return;
            await stop();
            if (keys !== "cancel") props.onChange(keys === "clear" ? null : keys);
          }}
        >
          {recording ? (
            t("shortcuts.record")
          ) : props.value ? (
            <span className="keys" dir="ltr">
              {labels(props.value, state.linux).map((k) => (
                <kbd key={k}>{k}</kbd>
              ))}
            </span>
          ) : (
            <span className="muted">{t("shortcuts.none")}</span>
          )}
        </button>
      )}
    </Row>
  );
}

export function ListRow(
  props: Base & {
    items: string[];
    empty: Key;
    placeholder: Key;
    /** One-click addition. */
    suggestion?: string | null;
    ltr?: boolean;
    children?: ReactNode;
    onChange: (items: string[]) => void;
  },
) {
  const { t } = useApp();
  const [draft, setDraft] = useState("");
  const { items, suggestion } = props;
  const add = (e: FormEvent) => {
    e.preventDefault();
    if (draft.trim()) props.onChange([...items, draft]);
    setDraft("");
  };
  return (
    <Row {...props} stacked>
      {(ids) => (
        <>
          {items.length ? (
            <ul className="chips">
              {items.map((item) => (
                <li key={item}>
                  <bdi>{item}</bdi>
                  <button
                    type="button"
                    aria-label={t("list.remove", { item })}
                    onClick={() => props.onChange(items.filter((i) => i !== item))}
                  >
                    ×
                  </button>
                </li>
              ))}
            </ul>
          ) : (
            <p className="muted">{t(props.empty)}</p>
          )}
          <form className="add" onSubmit={add}>
            <input
              {...ids}
              className="input"
              dir={props.ltr && draft ? "ltr" : draft ? "auto" : undefined}
              placeholder={t(props.placeholder)}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
            />
            <button className="button">{t("list.add")}</button>
            {suggestion && !items.includes(suggestion) && (
              <button
                type="button"
                className="button"
                onClick={() => props.onChange([...items, suggestion])}
              >
                {t("apps.last", { app: `\u2068${suggestion}\u2069` })}
              </button>
            )}
          </form>
          {props.children}
        </>
      )}
    </Row>
  );
}
