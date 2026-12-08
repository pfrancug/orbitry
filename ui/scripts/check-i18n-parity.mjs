// failing build when en/pl message keys drift (types also enforce parity in editors)
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const dir = fileURLToPath(new URL("../src/lib/i18n/", import.meta.url));

function keys(file) {
  const text = readFileSync(dir + file, "utf8");
  return [...text.matchAll(/^\s*"([^"]+)":/gm)].map((m) => m[1]);
}

const en = keys("en.ts");
const pl = keys("pl.ts");
const problems = [];
for (const [name, list] of [["en", en], ["pl", pl]]) {
  const dupes = list.filter((k, i) => list.indexOf(k) !== i);
  if (dupes.length) problems.push(`${name} duplicate keys: ${[...new Set(dupes)].join(", ")}`);
}
const enOnly = en.filter((k) => !pl.includes(k));
const plOnly = pl.filter((k) => !en.includes(k));
if (enOnly.length) problems.push(`missing in pl: ${enOnly.join(", ")}`);
if (plOnly.length) problems.push(`missing in en: ${plOnly.join(", ")}`);

if (problems.length) {
  console.error(`i18n key parity failed:\n${problems.join("\n")}`);
  process.exit(1);
}
console.log(`i18n parity ok: ${en.length} keys (en/pl)`);
