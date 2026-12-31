import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { type Key, useApp } from "./app-state";
import { Group, ListRow, NumberRow, Row, SelectRow, ShortcutRow, SwitchRow } from "./controls";

export function General() {
  const { t, state, save, setAutostart } = useApp();
  const s = state.settings;
  return (
    <>
      <Group>
        <SelectRow
          label="general.language"
          value={s.language}
          options={[
            ["en", "English"],
            ["fa", "فارسی"],
          ]}
          onChange={(language) => save({ language })}
        />
        <SwitchRow
          label="general.autostart"
          name="autostart"
          help={state.autostart === null ? "general.autostartDev" : "general.autostartHelp"}
          checked={state.autostart ?? false}
          disabled={state.autostart === null}
          onChange={setAutostart}
        />
        <SwitchRow
          label="general.notify"
          help="general.notifyHelp"
          checked={s.notifyOnFix}
          onChange={(notifyOnFix) => save({ notifyOnFix })}
        />
      </Group>
      <p className="muted">{t("general.version", { version: `\u2068${state.version}\u2069` })}</p>
    </>
  );
}

export function Shortcuts() {
  const { state, save } = useApp();
  const s = state.settings;
  return (
    <Group>
      <ShortcutRow
        label="shortcuts.smart"
        help="shortcuts.smartHelp"
        name="hotkeySmart"
        value={s.hotkeySmart}
        onChange={(keys) => save({ hotkeySmart: keys ?? "" })}
      />
      <ShortcutRow
        label="shortcuts.flip"
        help="shortcuts.flipHelp"
        name="hotkeyFlip"
        value={s.hotkeyFlip}
        onChange={(keys) => save({ hotkeyFlip: keys ?? "" })}
      />
      <ShortcutRow
        label="shortcuts.clipboard"
        help="shortcuts.clipboardHelp"
        name="hotkeyClipboard"
        optional
        value={s.hotkeyClipboard}
        onChange={(hotkeyClipboard) => save({ hotkeyClipboard })}
      />
    </Group>
  );
}

export function Fixing() {
  const { t, state, save } = useApp();
  const s = state.settings;
  return (
    <>
      <Group title={t("fixing.insert")}>
        <SelectRow
          label="fixing.inject"
          help="fixing.injectHelp"
          value={s.inject}
          options={[
            ["paste", t("fixing.paste")],
            ["type", t("fixing.type")],
          ]}
          onChange={(inject) => save({ inject })}
        />
        <SwitchRow
          label="fixing.restore"
          help="fixing.restoreHelp"
          checked={s.restoreClipboard}
          onChange={(restoreClipboard) => save({ restoreClipboard })}
        />
        <NumberRow
          label="fixing.timeout"
          help="fixing.timeoutHelp"
          name="copyTimeoutMs"
          min={100}
          max={2000}
          value={s.copyTimeoutMs}
          onChange={(copyTimeoutMs) => save({ copyTimeoutMs })}
        />
        <SwitchRow
          label="fixing.switch"
          help="fixing.switchHelp"
          checked={s.switchLayoutAfterFix}
          onChange={(switchLayoutAfterFix) => save({ switchLayoutAfterFix })}
        />
      </Group>
      <Group title={t("fixing.detection")}>
        <SelectRow
          label="fixing.variant"
          help="fixing.variantHelp"
          value={s.persianVariant}
          options={[
            ["auto", t("fixing.auto")],
            ["standard", t("fixing.standard")],
            ["legacy", t("fixing.legacy")],
          ]}
          onChange={(persianVariant) => save({ persianVariant })}
        />
        <SwitchRow
          label="fixing.digits"
          help="fixing.digitsHelp"
          checked={s.convertDigits}
          onChange={(convertDigits) => save({ convertDigits })}
        />
        <ListRow
          label="fixing.ignored"
          help="fixing.ignoredHelp"
          items={s.ignoredWords}
          empty="list.empty"
          placeholder="fixing.ignoredAdd"
          onChange={(ignoredWords) => save({ ignoredWords })}
        />
      </Group>
    </>
  );
}

export function Apps() {
  const { t, state, save } = useApp();
  const s = state.settings;
  const placeholder: Key = state.linux ? "apps.nameLinux" : "apps.name";
  return (
    <>
      <Group>
        <ListRow
          label="apps.excluded"
          help="apps.excludedHelp"
          items={s.excludedApps}
          empty="apps.excludedEmpty"
          placeholder={placeholder}
          suggestion={state.lastApp}
          ltr
          onChange={(excludedApps) => save({ excludedApps })}
        />
      </Group>
      <Group>
        <ListRow
          label="apps.terminals"
          help="apps.terminalsHelp"
          items={s.extraTerminals}
          empty="list.empty"
          placeholder={placeholder}
          ltr
          onChange={(extraTerminals) => save({ extraTerminals })}
        >
          <details>
            <summary>{t("apps.builtin", { count: String(state.builtinTerminals.length) })}</summary>
            <p className="muted" dir="ltr">
              {state.builtinTerminals.join(", ")}
            </p>
          </details>
        </ListRow>
      </Group>
    </>
  );
}

interface Preview {
  output: string;
  changed: boolean;
  tokens: { text: string; candidate: string; reason: Key; scores: [number, number] | null }[];
}

export interface TestInput {
  text: string;
  flip: boolean;
}

export function Test({ input, setInput }: { input: TestInput; setInput: (i: TestInput) => void }) {
  const { t, state } = useApp();
  const [result, setResult] = useState<Preview | null>(null);
  const { text, flip } = input;

  useEffect(() => {
    if (!text.trim()) {
      setResult(null);
      return;
    }
    let current = true;
    const timer = setTimeout(async () => {
      const r = await invoke<Preview>("preview", { text, flip });
      if (current) setResult(r);
    }, 150);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [text, flip, state.settings]);

  return (
    <>
      <Group>
        <Row label="test.input" help="test.private" stacked>
          {(ids) => (
            <textarea
              {...ids}
              className="input"
              rows={3}
              dir={text ? "auto" : undefined}
              spellCheck={false}
              placeholder={t("test.placeholder")}
              value={text}
              onChange={(e) => setInput({ text: e.target.value, flip })}
            />
          )}
        </Row>
        <SelectRow
          label="test.mode"
          value={flip ? "flip" : "smart"}
          options={[
            ["smart", t("shortcuts.smart")],
            ["flip", t("shortcuts.flip")],
          ]}
          onChange={(mode) => setInput({ text, flip: mode === "flip" })}
        />
      </Group>
      {result && (
        <Group title={t("test.output")}>
          <output className="result" dir="auto">
            {result.output}
          </output>
          {!result.changed && <p className="muted">{t("test.nothing")}</p>}
        </Group>
      )}
      {result && (
        <Group title={t("test.words")}>
          {result.tokens.length ? (
            <table>
              <thead>
                <tr>
                  {(["test.word", "test.candidate", "test.scores", "test.reason"] as const).map((k) => (
                    <th key={k} scope="col">
                      {t(k)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {result.tokens.map((w, i) => (
                  <tr key={i}>
                    <td>
                      <bdi>{w.text}</bdi>
                    </td>
                    <td>
                      <bdi>{w.candidate}</bdi>
                    </td>
                    <td>
                      <bdi dir="ltr" className="scores">{w.scores?.map((n) => n.toFixed(1)).join(" → ")}</bdi>
                    </td>
                    <td>{t(w.reason)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p className="muted">{t("test.flipped")}</p>
          )}
        </Group>
      )}
    </>
  );
}
