type Press = Pick<KeyboardEvent, "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

/**
 * The shortcut being pressed, e.g. `ctrl+alt+KeyJ`. It uses the physical key, so it is the same
 * with a Persian layout active. null while only modifiers are down.
 */
export function readChord(e: Press): string | "cancel" | "clear" | "leave" | null {
  if (!e.code || /^(Control|Alt|Shift|Meta|OS)(Left|Right)?$/.test(e.code)) return null;
  const mods = [
    e.ctrlKey && "ctrl",
    e.altKey && "alt",
    e.shiftKey && "shift",
    e.metaKey && "super",
  ].filter(Boolean);
  if (e.code === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey) return "leave";
  if (!mods.length && e.code === "Escape") return "cancel";
  if (!mods.length && e.code === "Backspace") return "clear";
  return [...mods, e.code].join("+");
}

/** Keycap texts of a stored shortcut. */
export function labels(keys: string, linux: boolean): string[] {
  return keys.split("+").map((k) => {
    if (k === "super") return linux ? "Super" : "Win";
    const key = k.replace(/^(Key|Digit)(?=.$)/, "");
    return key[0].toUpperCase() + key.slice(1);
  });
}
