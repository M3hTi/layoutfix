// Writes src-tauri/licenses.txt: the licence texts of every package that ends up in the program on
// this system. Runs before each bundle (beforeBuildCommand in tauri.conf.json).
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const cargo = (...args) =>
  execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });

// Only what is linked in: no build or test dependencies, no other platforms.
const linked = new Set(
  cargo("tree", "--locked", "-p", "layoutfix", "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}")
    .split("\n")
    .map((l) => l.split(" ").slice(0, 2).join("@").replace("@v", "@")),
);
const packages = JSON.parse(cargo("metadata", "--locked", "--format-version", "1"))
  .packages.filter((p) => p.source && linked.has(`${p.name}@${p.version}`))
  .map((p) => ({ ...p, dir: dirname(p.manifest_path) }));
for (const name of ["react", "react-dom", "scheduler", "@tauri-apps/api"]) {
  const dir = join(root, "ui/node_modules", name);
  const p = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  packages.push({ ...p, repository: p.repository?.url ?? p.repository, dir });
}
if (packages.length < 50) throw new Error(`only ${packages.length} packages found`);

const texts = new Map(); // licence text → packages that share it
const list = packages
  .sort((a, b) => a.name.localeCompare(b.name))
  .map((p) => {
    const id = `${p.name} ${p.version}`;
    if (!p.license && !p.license_file) throw new Error(`${id} has no licence`);
    const files = readdirSync(p.dir).filter((f) => /^(licen[cs]e|copying|notice|unlicense)/i.test(f));
    for (const f of files) {
      let text;
      try {
        text = readFileSync(join(p.dir, f), "utf8").replace(/\r/g, "").trim();
      } catch {
        continue; // a folder
      }
      texts.set(text, [...(texts.get(text) ?? []), id]);
    }
    return `${id}: ${p.license ?? p.license_file}, ${p.repository ?? "https://crates.io/crates/" + p.name}`;
  });
const line = "=".repeat(80);
writeFileSync(
  join(root, "src-tauri/licenses.txt"),
  [
    "LayoutFix contains these packages. Their source code is at the addresses below.\n",
    ...list,
    ...[...texts].map(([text, used]) => `\n${line}\n${used.join(", ")}\n${line}\n\n${text}`),
  ].join("\n") + "\n",
);
console.log(`licenses.txt: ${packages.length} packages, ${texts.size} texts`);
