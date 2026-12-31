import assert from "node:assert/strict";
import { test } from "node:test";
import { labels, readChord } from "./chord.ts";

const press = (code: string, mods = "") => ({
  code,
  ctrlKey: mods.includes("c"),
  altKey: mods.includes("a"),
  shiftKey: mods.includes("s"),
  metaKey: mods.includes("m"),
});

test("records modifiers in a fixed order, by physical key", () => {
  assert.equal(readChord(press("KeyJ", "sac")), "ctrl+alt+shift+KeyJ");
  assert.equal(readChord(press("Space", "m")), "super+Space");
  assert.equal(readChord(press("KeyJ")), "KeyJ"); // Rust explains what's missing
});

test("waits while only modifiers are down", () => {
  for (const code of ["ControlLeft", "AltRight", "ShiftLeft", "MetaLeft"])
    assert.equal(readChord(press(code, "c")), null);
  assert.equal(readChord(press("", "c")), null); // a key the browser can't name
});

test("Esc, Backspace and Tab have their own meaning only without modifiers", () => {
  assert.equal(readChord(press("Escape")), "cancel");
  assert.equal(readChord(press("Backspace")), "clear");
  assert.equal(readChord(press("Tab")), "leave");
  assert.equal(readChord(press("Backspace", "ca")), "ctrl+alt+Backspace");
});

test("labels", () => {
  assert.deepEqual(labels("ctrl+alt+space", false), ["Ctrl", "Alt", "Space"]);
  assert.deepEqual(labels("super+shift+KeyJ", false), ["Win", "Shift", "J"]);
  assert.deepEqual(labels("super+Digit1", true), ["Super", "1"]);
});
