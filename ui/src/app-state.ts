import { createContext, useContext } from "react";
import en from "./locales/en.json";
import fa from "./locales/fa.json";

export type Key = keyof typeof en;
export type Language = "en" | "fa";

// Mirrors `Settings` and `State` in src-tauri/src.
export interface Settings {
  language: Language;
  notifyOnFix: boolean;
  hotkeySmart: string;
  hotkeyFlip: string;
  hotkeyClipboard: string | null;
  inject: "paste" | "type";
  restoreClipboard: boolean;
  copyTimeoutMs: number;
  switchLayoutAfterFix: boolean;
  persianVariant: "auto" | "standard" | "legacy";
  convertDigits: boolean;
  ignoredWords: string[];
  excludedApps: string[];
  extraTerminals: string[];
}

export interface State {
  settings: Settings;
  /** Setting name → locale key. */
  errors: Record<string, Key>;
  autostart: boolean | null;
  builtinTerminals: string[];
  lastApp: string | null;
  version: string;
  linux: boolean;
}

export type Translate = (key: Key, vars?: Record<string, string>) => string;

export function translator(lang: Language): Translate {
  const strings: Record<Key, string> = lang === "fa" ? fa : en;
  return (key, vars = {}) =>
    strings[key].replace(/\{(\w+)\}/g, (all, name: string) => vars[name] ?? all);
}

export interface App {
  state: State;
  t: Translate;
  save: (patch: Partial<Settings>) => void;
  setAutostart: (on: boolean) => void;
}

export const AppContext = createContext<App>(null!);
export const useApp = () => useContext(AppContext);
