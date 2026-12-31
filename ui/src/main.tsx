import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { AppContext, type Settings, type State, translator } from "./app-state";
import { Apps, Fixing, General, Shortcuts, Test } from "./pages";
import "./style.css";

const PAGES = ["general", "shortcuts", "fixing", "apps", "test"] as const;

function Window() {
  const [state, setState] = useState<State | null>(null);
  const [failed, setFailed] = useState(false);
  const [page, setPage] = useState<(typeof PAGES)[number]>("general");
  const [testInput, setTestInput] = useState({ text: "", flip: false });
  /** What the user asked for, including changes Rust hasn't answered yet. */
  const wanted = useRef<Settings>(null!);
  const calls = useRef(0);

  // Only the answer to the newest call counts, so quick changes can't undo each other.
  const call = async (command: string, args?: Record<string, unknown>) => {
    const n = ++calls.current;
    try {
      const next = await invoke<State>(command, args);
      if (n !== calls.current) return;
      wanted.current = next.settings;
      setState(next);
      setFailed(false);
    } catch {
      setFailed(true);
    }
  };

  useEffect(() => {
    const load = () => void call("load");
    load();
    // The last used app, start at login and other apps' shortcuts may have changed meanwhile.
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, []);

  const language = state?.settings.language ?? "en";
  const t = useMemo(() => translator(language), [language]);
  useLayoutEffect(() => {
    document.documentElement.lang = language;
    document.documentElement.dir = language === "fa" ? "rtl" : "ltr";
  }, [language]);

  const banner = failed ? "error.load" : state?.errors.file;
  if (!state) return failed ? <p role="alert">{t("error.load")}</p> : null;

  const save = (patch: Partial<Settings>) => {
    wanted.current = { ...wanted.current, ...patch };
    setState({ ...state, settings: wanted.current });
    void call("save", { settings: wanted.current });
  };
  const setAutostart = (on: boolean) => {
    setState({ ...state, autostart: on });
    void call("set_autostart", { on });
  };

  return (
    <AppContext value={{ state, t, save, setAutostart }}>
      <nav>
        {PAGES.map((p) => (
          <button
            key={p}
            type="button"
            aria-current={p === page ? "page" : undefined}
            onClick={() => setPage(p)}
          >
            {t(`page.${p}`)}
          </button>
        ))}
      </nav>
      <main key={page}>
        <h1>{t(`page.${page}`)}</h1>
        <div className="content">
          {banner && (
            <p className="banner" role="alert">
              {t(banner)}
            </p>
          )}
          {page === "general" && <General />}
          {page === "shortcuts" && <Shortcuts />}
          {page === "fixing" && <Fixing />}
          {page === "apps" && <Apps />}
          {page === "test" && <Test input={testInput} setInput={setTestInput} />}
        </div>
      </main>
    </AppContext>
  );
}

createRoot(document.getElementById("root")!).render(<Window />);
