// Drift check: UI `AppConfig` type vs the committed /api/config key fixture
// (crates/core/tests/fixtures/api-config-keys.json, asserted by a core test).
// Run: npm run check:config-fixture
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const uiRoot = join(here, "..");

const fixture = JSON.parse(
  readFileSync(join(uiRoot, "../crates/core/tests/fixtures/api-config-keys.json"), "utf8"),
).sort();

const types = readFileSync(join(uiRoot, "src/lib/types.ts"), "utf8");
const start = types.indexOf("export type AppConfig = {");
if (start < 0) {
  console.error("check-config-fixture: AppConfig type not found in src/lib/types.ts");
  process.exit(1);
}
const block = types.slice(start).split("\n};")[0];
const keys = [...block.matchAll(/^ {2}([A-Za-z]\w*)\??:/gm)].map((m) => m[1]).sort();

const missing = fixture.filter((k) => !keys.includes(k));
const extra = keys.filter((k) => !fixture.includes(k));
if (missing.length || extra.length) {
  console.error("check-config-fixture: AppConfig keys drifted from api-config-keys.json");
  if (missing.length) console.error("  in fixture, missing in AppConfig:", missing.join(", "));
  if (extra.length) console.error("  in AppConfig, missing in fixture:", extra.join(", "));
  process.exit(1);
}
console.log(`check-config-fixture: OK (${keys.length} keys match)`);
