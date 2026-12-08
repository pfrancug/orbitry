import { migrateClientStorage } from "./storage";
import { en } from "./i18n/en";
import { pl } from "./i18n/pl";

const tables: Record<Locale, Readonly<Record<string, string>>> = { en, pl };

export type Locale = "en" | "pl";

const STORAGE_KEY = "orbitry.locale";

export const i18n = $state({
  locale: "en" as Locale,
});

export function detectLocale(): Locale {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === "en" || saved === "pl") return saved;
  } catch {
    // Private mode can block storage.
  }
  const lang =
    (typeof navigator !== "undefined" && (navigator.languages?.[0] || navigator.language)) || "en";
  return lang.toLowerCase().startsWith("pl") ? "pl" : "en";
}

export function initLocale() {
  migrateClientStorage();
  i18n.locale = detectLocale();
  document.documentElement.lang = i18n.locale;
}

export function setLocale(locale: Locale) {
  i18n.locale = locale;
  document.documentElement.lang = i18n.locale;
  try {
    localStorage.setItem(STORAGE_KEY, locale);
  } catch {
    // Private mode can block storage.
  }
}

export function t(key: string, vars?: Record<string, string | number>): string {
  const table = tables[i18n.locale];
  let text = table[key] ?? tables.en[key] ?? key;
  if (vars) {
    for (const [name, value] of Object.entries(vars)) {
      text = text.replaceAll(`{${name}}`, String(value));
    }
  }
  return text;
}

export type PluralCategory = "one" | "few" | "many" | "other";

/** CLDR plural category for `count` in the active locale (en: one/other; pl: one/few/many/other). */
export function pluralCategory(count: number, locale: Locale = i18n.locale): PluralCategory {
  try {
    const category = new Intl.PluralRules(locale).select(count);
    return category === "one" || category === "few" || category === "many" ? category : "other";
  } catch {
    return count === 1 ? "one" : "other";
  }
}

/**
 * Locale-aware plural lookup: resolves `${key}.${category}` for the active
 * locale, falling back to `.other`, `.many`, `.few`, then the bare key.
 * `{count}` is injected automatically; extra vars are passed through to `t`.
 * Use for full phrases ("{count} projects") and for bare nouns next to a
 * separately rendered number alike — noun keys carry no `{count}` placeholder.
 */
export function tPlural(
  key: string,
  count: number,
  vars?: Record<string, string | number>,
): string {
  const category = pluralCategory(count);
  const table = tables[i18n.locale];
  const candidates = [`${key}.${category}`, `${key}.other`, `${key}.many`, `${key}.few`, key];
  const resolved =
    candidates.find((candidate) => candidate in table) ??
    candidates.find((candidate) => candidate in en) ??
    `${key}.${category}`;
  return t(resolved, { count, ...vars });
}

export const messages = { en, pl };
