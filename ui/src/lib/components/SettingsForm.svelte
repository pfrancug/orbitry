<script lang="ts">
  import { addPattern, addRoot, browseFolder, clearLanPassword, dash, removePattern, removeRoot, setAhkPlugin, setAutoCheckUpdates, setConfigBridge, setLanAccess, setLanPassword, setLogLimitMb, addIgnoredProject, removeIgnoredProject, setDesktopNotifications, setModelsIncludeDocs, setOpenInTarget, setScanGitOnly, setStartWithSystem, setTechPlugin } from "$lib/dashboard.svelte";
  import { logout } from "$lib/api";
  import { desktopOs, formatCheckedAt, pathsEqual, resolveOpenIn, shortPath } from "$lib/format";
  import { i18n, setLocale, t, type Locale } from "$lib/i18n.svelte";
  import { checkForUpdate, installUpdate, update } from "$lib/update.svelte";
  import type { OpenInKind, ScriptKind, ScriptScope } from "$lib/types";
  import Icon from "./Icon.svelte";
  import PluginCard from "./plugins/PluginCard.svelte";

  const CHANGELOG_URL = "https://github.com/pfrancug/orbitry/blob/main/changelog.md";

  type SettingsCategory = "general" | "network" | "appearance" | "openin" | "scanning" | "plugins" | "about";

  const locale = $derived(i18n.locale);

  // Plugin cards consume the aggregated `plugins` registry payload first
  // and fall back to the legacy per-plugin fields on older servers.
  const nodePluginStatus = $derived(
    (dash.config?.plugins ?? []).find((entry) => entry.id === "config-bridge")?.bridge
      ?? dash.config?.bridgeStatus,
  );
  const bridgeEnabled = $derived(dash.config ? dash.config.configBridge !== "off" : false);
  const ahkPluginStatus = $derived(
    (dash.config?.plugins ?? []).find((entry) => entry.id === "ahk")?.ahk
      ?? dash.config?.ahkStatus,
  );
  function pluginEntry(id: string) {
    return (dash.config?.plugins ?? []).find((entry) => entry.id === id) ?? null;
  }

  // Presentation metadata for the uniform Technologies cards, in registry
  // order. Data comes from the `plugins[]` payload (plus legacy fallbacks
  // above); toggles write the existing config keys.
  type PluginDef = {
    id: string;
    uiId: string;
    headingKey: string;
    purposeKey: string;
    enableKey: string;
    officialUrl: string | null;
  };
  const pluginDefs: PluginDef[] = [
    { id: "ahk", uiId: "ahk", headingKey: "settings.plugin.ahk", purposeKey: "settings.plugin.ahk.purpose", enableKey: "settings.plugin.ahk.enable", officialUrl: "https://www.autohotkey.com" },
    { id: "node", uiId: "node", headingKey: "settings.plugin.langNode", purposeKey: "settings.plugin.langNode.purpose", enableKey: "settings.plugin.langNode.enable", officialUrl: "https://nodejs.org" },
    { id: "rust", uiId: "rust", headingKey: "settings.plugin.langRust", purposeKey: "settings.plugin.langRust.purpose", enableKey: "settings.plugin.langRust.enable", officialUrl: "https://www.rust-lang.org" },
    { id: "python", uiId: "python", headingKey: "settings.plugin.langPython", purposeKey: "settings.plugin.langPython.purpose", enableKey: "settings.plugin.langPython.enable", officialUrl: "https://www.python.org" },
    { id: "docker", uiId: "docker", headingKey: "settings.plugin.langDocker", purposeKey: "settings.plugin.langDocker.purpose", enableKey: "settings.plugin.langDocker.enable", officialUrl: "https://www.docker.com" },
    { id: "swift", uiId: "swift", headingKey: "settings.plugin.langSwift", purposeKey: "settings.plugin.langSwift.purpose", enableKey: "settings.plugin.langSwift.enable", officialUrl: "https://www.swift.org" },
    { id: "go", uiId: "go", headingKey: "settings.plugin.langGo", purposeKey: "settings.plugin.langGo.purpose", enableKey: "settings.plugin.langGo.enable", officialUrl: "https://go.dev" },
  ];

  function pluginEnabled(def: PluginDef): boolean {
    const config = dash.config;
    if (!config) return false;
    switch (def.id) {
      case "ahk": return config.ahkPlugin !== false;
      case "node": return config.langNode !== false;
      case "rust": return config.langRust !== false;
      case "python": return config.langPython !== false;
      case "docker": return config.langDocker !== false;
      case "swift": return config.langSwift !== false;
      case "go": return config.langGo !== false;
      default: return pluginEntry(def.id)?.enabled ?? false;
    }
  }

  function togglePlugin(def: PluginDef, enabledOn: boolean) {
    switch (def.id) {
      case "ahk": void setAhkPlugin(enabledOn); break;
      case "node": void setTechPlugin("langNode", enabledOn); break;
      case "rust": void setTechPlugin("langRust", enabledOn); break;
      case "python": void setTechPlugin("langPython", enabledOn); break;
      case "docker": void setTechPlugin("langDocker", enabledOn); break;
      case "swift": void setTechPlugin("langSwift", enabledOn); break;
      case "go": void setTechPlugin("langGo", enabledOn); break;
      default: break;
    }
  }

  function pluginToggleDisabled(def: PluginDef): boolean {
    return def.id === "ahk" && ahkPluginStatus?.windows === false;
  }

  function pluginToggleTitle(def: PluginDef): string | undefined {
    return def.id === "ahk" && ahkPluginStatus?.windows === false
      ? (ahkPluginStatus.reason ?? undefined)
      : undefined;
  }

  let category = $state<SettingsCategory>("general");
  let kind = $state<ScriptKind>("dev");
  let scope = $state<ScriptScope>("shared");
  let pattern = $state("");
  let ignoreDraft = $state("");
  let lanPasswordDraft = $state("");
  let lanPasswordConfirm = $state("");
  let lanCurrentPasswordDraft = $state("");

  const categories = $derived(
    [
      { id: "general" as const, label: t("settings.cat.general") },
      { id: "network" as const, label: t("settings.cat.network") },
      { id: "appearance" as const, label: t("settings.cat.appearance") },
      { id: "openin" as const, label: t("settings.cat.openIn") },
      { id: "scanning" as const, label: t("settings.cat.scanning") },
      { id: "plugins" as const, label: t("settings.cat.plugins") },
      { id: "about" as const, label: t("settings.cat.about") },
    ] as const,
  );

  async function saveLanPassword(event: Event) {
    event.preventDefault();
    if (!lanPasswordDraft.trim()) return;
    if (dash.config?.lanPasswordSet && !lanCurrentPasswordDraft.trim()) {
      dash.error = t("settings.network.currentPasswordRequired");
      return;
    }
    if (lanPasswordDraft !== lanPasswordConfirm) {
      dash.error = t("settings.network.passwordMismatch");
      return;
    }
    await setLanPassword(lanPasswordDraft, lanCurrentPasswordDraft || undefined);
    lanPasswordDraft = "";
    lanPasswordConfirm = "";
    lanCurrentPasswordDraft = "";
  }

  async function removeLanPassword() {
    if (dash.config?.lanPasswordSet && !lanCurrentPasswordDraft.trim()) {
      dash.error = t("settings.network.currentPasswordRequired");
      return;
    }
    await clearLanPassword(lanCurrentPasswordDraft || undefined);
    lanCurrentPasswordDraft = "";
  }

  async function onLogout() {
    try {
      await logout();
      window.location.href = "/login";
    } catch (err: unknown) {
      dash.error = err instanceof Error ? err.message : t("login.failed");
    }
  }

  async function submit(event: Event) {
    event.preventDefault();
    const value = pattern.trim();
    if (!value) return;
    await addPattern({ kind, scope, pattern: value });
    pattern = "";
  }

  const openIn = $derived(resolveOpenIn(dash.config));
  const explorerSettingLabel = $derived(
    desktopOs() === "windows"
      ? t("panel.explorer.windows")
      : desktopOs() === "mac"
        ? t("panel.explorer.mac")
        : t("panel.explorer.linux"),
  );
  const openInOptions = $derived(
    [
      { kind: "terminal" as OpenInKind, label: t("panel.terminal"), checked: openIn.terminal },
      { kind: "vscode" as OpenInKind, label: "VS Code", checked: openIn.vscode },
      { kind: "cursor" as OpenInKind, label: t("panel.cursor"), checked: openIn.cursor },
      { kind: "explorer" as OpenInKind, label: explorerSettingLabel, checked: openIn.explorer },
    ] as const,
  );
  const ignored = $derived(dash.config?.ignoredProjects ?? []);
  const ignorable = $derived(
    (dash.groups ?? []).filter(
      (group) => !ignored.some((id) => pathsEqual(id, group.id) || pathsEqual(id, group.path) || id === group.name),
    ),
  );

  function ignoredLabel(id: string): string {
    const group = (dash.groups ?? []).find(
      (item) => pathsEqual(item.id, id) || pathsEqual(item.path, id) || item.name === id,
    );
    return group?.name ?? shortPath(id);
  }

  function isKnownIgnored(id: string): boolean {
    return (dash.groups ?? []).some((group) => pathsEqual(group.id, id) || pathsEqual(group.path, id));
  }

  async function submitIgnore(event: Event) {
    event.preventDefault();
    if (!ignoreDraft) return;
    await addIgnoredProject(ignoreDraft);
    ignoreDraft = ignorable[0]?.id ?? "";
  }
</script>

{#if dash.config}
  <div class="settings-layout" data-locale={locale}>
    <nav class="settings-nav" aria-label={t("settings.title")}>
      {#each categories as item (item.id)}
        <button
          type="button"
          class="settings-nav-btn"
          class:active={category === item.id}
          aria-current={category === item.id ? "page" : undefined}
          onclick={() => (category = item.id)}
        >
          {item.label}
        </button>
      {/each}
    </nav>

    <div class="settings-panels" data-category={category}>
      {#if category === "general"}
        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.folders")}</h2>
          <p class="settings-hint">{t("settings.foldersHint")}</p>
          <form class="root-form" onsubmit={addRoot}>
            <label class="sr-only" for="root-path">{t("settings.folderLabel")}</label>
            <input
              id="root-path"
              bind:value={dash.rootDraft}
              placeholder={t("settings.folderPh")}
              spellcheck="false"
            />
            <button type="button" disabled={dash.saving} onclick={() => browseFolder()}>{t("settings.browse")}</button>
            <button type="submit" disabled={dash.saving || !dash.rootDraft.trim()}>{t("settings.addFolder")}</button>
          </form>
          <div class="root-list">
            {#each dash.config.roots as root (root)}
              <button class="root-chip" type="button" onclick={() => removeRoot(root)} title={t("settings.removeFolder")}>
                <span>{root}</span>
                <i aria-hidden="true">×</i>
              </button>
            {/each}
            {#if dash.config.roots.length === 0}
              <p class="hint">{t("settings.noFolders")}</p>
            {/if}
          </div>
        </section>

        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.ignore")}</h2>
          <p class="settings-hint">{t("settings.ignoreHint")}</p>
          <form class="root-form" onsubmit={submitIgnore}>
            <label class="sr-only" for="ignore-project">{t("settings.ignoreSelect")}</label>
            <select
              id="ignore-project"
              bind:value={ignoreDraft}
              disabled={dash.saving || ignorable.length === 0}
            >
              <option value="">{t("settings.ignoreSelect")}</option>
              {#each ignorable as group (group.id)}
                <option value={group.id}>{group.name}</option>
              {/each}
            </select>
            <button type="submit" data-ignore-add disabled={dash.saving || !ignoreDraft}>{t("settings.ignoreAdd")}</button>
          </form>
          <div class="root-list" data-ignore-list>
            {#each ignored as id (id)}
              <button
                class="root-chip"
                type="button"
                data-ignore-chip={id}
                onclick={() => removeIgnoredProject(id)}
                title={t("settings.ignoreRemove")}
              >
                <span title={id}>{ignoredLabel(id)}</span>
                {#if !isKnownIgnored(id)}
                  <em class="muted">{t("settings.ignoreMissing")}</em>
                {/if}
                <i aria-hidden="true">×</i>
              </button>
            {/each}
            {#if ignored.length === 0}
              <p class="hint">{t("settings.ignoreEmpty")}</p>
            {/if}
          </div>
        </section>

        <section class="settings-card">
          <label class="check-row autostart-row">
            <input
              type="checkbox"
              checked={dash.config.autostart?.enabled === true}
              disabled={dash.saving}
              onchange={(event) => setStartWithSystem(event.currentTarget.checked)}
            />
            {t("autostart.system")}
          </label>
          <p class="hint">{t("autostart.systemHint")}</p>
          {#if dash.config.autostart?.stale}
            <p class="hint">{t("autostart.stale")}</p>
          {/if}
        </section>

        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.notifications")}</h2>
          <label class="check-row autostart-row">
            <input
              type="checkbox"
              checked={dash.config.desktopNotifications === true}
              disabled={dash.saving}
              onchange={(event) => setDesktopNotifications(event.currentTarget.checked)}
            />
            {t("settings.notifications")}
          </label>
          <p class="hint">{t("settings.notificationsHint")}</p>
        </section>

        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.logs")}</h2>
          <p class="hint">{t("settings.logsHint")}</p>
          <label class="log-limit-row">
            <select
              value={dash.config.logLimitMb ?? 10}
              disabled={dash.saving}
              onchange={(event) => setLogLimitMb(Number((event.currentTarget as HTMLSelectElement).value))}
            >
              {#each [2, 5, 10, 25, 50, 100] as size (size)}
                <option value={size}>{size} MB</option>
              {/each}
            </select>
          </label>
        </section>
      {:else if category === "network"}
        <section class="settings-card" data-settings="network">
          <h2 class="settings-heading">{t("settings.network.title")}</h2>
          <p class="settings-hint">{t("settings.network.hint")}</p>
          <label class="check-row autostart-row" title={!dash.config.lanPasswordSet ? t("settings.network.passwordRequired") : undefined}>
            <input
              type="checkbox"
              checked={dash.config.lanAccess === true}
              disabled={dash.saving || !dash.config.lanPasswordSet}
              onchange={(event) => setLanAccess(event.currentTarget.checked)}
            />
            {t("settings.network.lanAccess")}
          </label>
          <p class="hint">{t("settings.network.lanAccessHint")}</p>
          {#if dash.config.lanAccess === true}
            <p class="hint warn-hint">{t("settings.network.trustedLanWarning")}</p>
          {/if}
          {#if dash.config.lanRestartRequired}
            <p class="hint warn-hint">{t("settings.network.restartRequired")}</p>
          {/if}
          <p class="hint">{t("settings.network.firewallHint")}</p>

          <h3 class="settings-subheading">{t("settings.network.password")}</h3>
          <p class="hint">
            {dash.config.lanPasswordSet ? t("settings.network.passwordSet") : t("settings.network.passwordUnset")}
          </p>
          <form class="root-form lan-password-form" class:lan-password-form-reauth={dash.config.lanPasswordSet} onsubmit={saveLanPassword}>
            {#if dash.config.lanPasswordSet}
              <label class="sr-only" for="lan-current-password">{t("settings.network.currentPassword")}</label>
              <input
                id="lan-current-password"
                type="password"
                autocomplete="current-password"
                bind:value={lanCurrentPasswordDraft}
                placeholder={t("settings.network.currentPassword")}
                disabled={dash.saving}
              />
            {/if}
            <label class="sr-only" for="lan-password">{t("settings.network.password")}</label>
            <input
              id="lan-password"
              type="password"
              autocomplete="new-password"
              bind:value={lanPasswordDraft}
              placeholder={t("settings.network.passwordPh")}
              disabled={dash.saving}
            />
            <label class="sr-only" for="lan-password-confirm">{t("settings.network.passwordConfirm")}</label>
            <input
              id="lan-password-confirm"
              type="password"
              autocomplete="new-password"
              bind:value={lanPasswordConfirm}
              placeholder={t("settings.network.passwordConfirmPh")}
              disabled={dash.saving}
            />
            <button type="submit" disabled={dash.saving || !lanPasswordDraft.trim()}>
              {dash.config.lanPasswordSet ? t("settings.network.passwordChange") : t("settings.network.passwordSave")}
            </button>
          </form>
          {#if dash.config.lanPasswordSet}
            <div class="page-actions" style="margin-top: 0.55rem;">
              <button class="btn ghost" type="button" disabled={dash.saving} onclick={removeLanPassword}>
                {t("settings.network.passwordClear")}
              </button>
              <button class="btn ghost" type="button" onclick={onLogout}>
                {t("settings.network.logout")}
              </button>
            </div>
          {/if}

          <h3 class="settings-subheading">{t("settings.network.urls")}</h3>
          {#if (dash.config.lanUrls ?? []).length === 0}
            <p class="hint">{t("settings.network.urlsEmpty")}</p>
          {:else}
            <ul class="lan-url-list">
              {#each dash.config.lanUrls ?? [] as url (url)}
                <li><code>{url}</code></li>
              {/each}
            </ul>
          {/if}
          {#if dash.config.lanAccess && dash.config.lanBound}
            <p class="hint">{t("settings.network.urlsLive")}</p>
          {:else}
            <p class="hint">{t("settings.network.urlsPreview")}</p>
          {/if}
        </section>
      {:else if category === "appearance"}
        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.language")}</h2>
          <p class="settings-hint">{t("settings.languageHint")}</p>
          <div class="segmented">
            {#each ([["en", "settings.lang.en"], ["pl", "settings.lang.pl"]] as const) as option (option[0])}
              <button
                type="button"
                class:active={locale === option[0]}
                onclick={() => setLocale(option[0] as Locale)}
              >
                {t(option[1])}
              </button>
            {/each}
          </div>
        </section>
      {:else if category === "openin"}
        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.openIn")}</h2>
          <p class="settings-hint">{t("settings.openInHint")}</p>
          <div class="open-in-list">
            {#each openInOptions as option (option.kind)}
              <label class="check-row autostart-row">
                <input
                  type="checkbox"
                  checked={option.checked}
                  disabled={dash.saving}
                  onchange={(event) => setOpenInTarget(option.kind, event.currentTarget.checked)}
                />
                {option.label}
              </label>
            {/each}
          </div>
        </section>
      {:else if category === "scanning"}
        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.builtin")}</h2>
          <div class="chips">
            {#each dash.config.defaultPatterns as item (`${item.kind}-${item.pattern}`)}
              <span class="chip quiet">
                <em>{item.kind}</em>
                {item.pattern}
              </span>
            {/each}
          </div>
        </section>

        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.custom")}</h2>
          <p class="settings-hint">{t("settings.customHint")}</p>
          <form class="pattern-form" onsubmit={submit}>
            <select bind:value={kind}>
              <option value="dev">{t("settings.kind.dev")}</option>
              <option value="preview">{t("settings.kind.preview")}</option>
              <option value="build">{t("settings.kind.build")}</option>
            </select>
            <select bind:value={scope}>
              <option value="shared">{t("settings.scope.shared")}</option>
              <option value="fe">{t("settings.scope.fe")}</option>
              <option value="be">{t("settings.scope.be")}</option>
            </select>
            <input bind:value={pattern} placeholder={t("settings.patternPh")} spellcheck="false" />
            <button type="submit" disabled={dash.saving || !pattern.trim()}>{t("settings.add")}</button>
          </form>
          <div class="custom-list">
            {#if dash.config.scriptPatterns.length === 0}
              <p class="hint">{t("settings.noPatterns")}</p>
            {:else}
              {#each dash.config.scriptPatterns as item, index (`${item.kind}-${item.scope}-${item.pattern}-${index}`)}
                <button class="root-chip" type="button" onclick={() => removePattern(index)} title={t("settings.removePattern")}>
                  <span>{item.kind} · {item.scope} · {item.pattern}</span>
                  <i aria-hidden="true">×</i>
                </button>
              {/each}
            {/if}
          </div>
        </section>

        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.modelsScan")}</h2>
          <p class="settings-hint">{t("settings.modelsScanHint")}</p>
          <label class="check-row autostart-row">
            <input
              type="checkbox"
              checked={dash.config.modelsIncludeDocs === true}
              disabled={dash.saving}
              onchange={(event) => setModelsIncludeDocs(event.currentTarget.checked)}
            />
            {t("settings.modelsIncludeDocs")}
          </label>
          <p class="settings-hint">{t("settings.scanGitOnlyHint")}</p>
          <label class="check-row autostart-row">
            <input
              type="checkbox"
              checked={dash.config.scanGitOnly !== false}
              disabled={dash.saving}
              onchange={(event) => setScanGitOnly(event.currentTarget.checked)}
            />
            {t("settings.scanGitOnly")}
          </label>
        </section>
      {:else if category === "plugins"}
        <section class="settings-card">
          <h2 class="settings-heading" data-plugins-title>{t("settings.plugins.title")}</h2>
          <p class="settings-hint">{t("settings.plugins.intro")}</p>
        </section>

        <div class="plugin-grid">
          {#each pluginDefs as def (def.id)}
            <PluginCard
              uiId={def.uiId}
              headingKey={def.headingKey}
              purposeKey={def.purposeKey}
              enableKey={def.enableKey}
              officialUrl={def.officialUrl}
              entry={pluginEntry(def.id)}
              bridge={def.id === "node"
                ? {
                    enabled: bridgeEnabled,
                    status: nodePluginStatus ?? null,
                    saving: dash.saving,
                    onToggle: (enabledOn: boolean) => {
                      void setConfigBridge(enabledOn ? "on" : "off");
                    },
                  }
                : null}
              ahkStatus={ahkPluginStatus}
              enabled={pluginEnabled(def)}
              saving={dash.saving}
              toggleDisabled={pluginToggleDisabled(def)}
              toggleTitle={pluginToggleTitle(def)}
              onToggle={(enabledOn) => togglePlugin(def, enabledOn)}
            />
          {/each}
        </div>
      {:else if category === "about"}
        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.updates")}</h2>
          <p class="hint version-line">
            <span>
              {t("settings.updatesOn", { version: update.current || "dev" })}
              {#if update.dev}
                {t("settings.updatesDev")}
              {:else if update.updateAvailable && update.latest}
                {t("settings.updatesAvailable", { version: update.latest })}
              {:else if update.latest}
                {t("settings.updatesCurrent")}
              {/if}
            </span>
            <a class="changelog-link" href={CHANGELOG_URL} target="_blank" rel="noreferrer">
              <Icon name="external" size={12} />
              {t("settings.changelog")}
            </a>
          </p>
          <label class="check-row">
            <input
              type="checkbox"
              checked={dash.config.autoCheckUpdates !== false}
              disabled={dash.saving}
              onchange={(event) => setAutoCheckUpdates(event.currentTarget.checked)}
            />
            {t("settings.autoCheck")}
          </label>
          <div class="bridge-row update-check-row">
            <button type="button" disabled={update.checking || update.dev} onclick={() => checkForUpdate()}>
              {update.checking ? t("settings.checking") : t("settings.checkNow")}
            </button>
            <div class="update-inline">
              {#if update.checking}
                <span class="hint">{t("settings.checkingUpdates")}</span>
              {:else if update.error}
                <span class="hint error">{update.error}</span>
              {:else if update.updateAvailable && update.latest}
                <span class="hint">
                  {t("settings.updatesAvailable", { version: update.latest })}
                  {#if update.notesUrl}
                    <a href={update.notesUrl} target="_blank" rel="noreferrer">{t("settings.releaseNotes")}</a>
                  {/if}
                </span>
                <button type="button" class="primary" disabled={update.installing || update.dev} onclick={() => installUpdate()}>
                  {update.installing ? t("settings.updating") : t("settings.update")}
                </button>
              {:else if update.current}
                <span class="hint">
                  {t("settings.latest", { version: update.current })}
                  {#if update.checkedAt}
                    · {t("settings.checked", { time: formatCheckedAt(update.checkedAt) })}
                  {/if}
                </span>
              {/if}
            </div>
          </div>
        </section>
      {/if}
    </div>
  </div>
{/if}

<style>
  .settings-layout {
    display: flex;
    align-items: flex-start;
    gap: 1rem;
    width: 100%;
  }
  .settings-nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 0 0 10rem;
    width: 10rem;
    position: sticky;
    top: 0.5rem;
  }
  .settings-nav-btn {
    display: block;
    width: 100%;
    text-align: left;
    padding: 0.45rem 0.65rem;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: transparent;
    color: var(--muted);
    font-size: var(--font-size-sm);
    font-weight: 550;
    cursor: pointer;
    line-height: 1.25;
  }
  .settings-nav-btn:hover:not(.active) {
    color: var(--text);
    background: color-mix(in srgb, var(--panel, #15161c) 70%, transparent);
  }
  .settings-nav-btn.active {
    color: var(--text);
    background: color-mix(in srgb, var(--panel, #15161c) 88%, transparent);
    border-color: var(--line);
    font-weight: 650;
  }
  .settings-panels {
    display: flex;
    flex-direction: column;
    gap: 1rem;
    flex: 1;
    min-width: 0;
  }
  .check-row {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    margin: 0.65rem 0 0.85rem;
    font-size: var(--font-size-xs);
  }
  .autostart-row { margin: 0 0 0.45rem; }
  .open-in-list {
    display: grid;
    gap: 2px;
    margin-top: 0.35rem;
  }
  .open-in-list .check-row {
    margin: 0;
    min-height: 28px;
  }
  .log-limit-row { margin-top: 0.55rem; }
  .log-limit-row select { min-width: 8rem; }
  .update-check-row {
    align-items: flex-start;
    flex-wrap: wrap;
    gap: 0.75rem;
  }
  .update-inline {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.55rem 0.75rem;
    min-width: 0;
    flex: 1;
  }
  .update-inline .hint { margin: 0; }
  .update-inline .error { color: var(--danger); }
  .update-inline a { color: var(--accent); }
  .version-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.45rem 0.75rem;
  }
  .changelog-link {
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    color: var(--accent);
    text-decoration: none;
    font-size: var(--font-size-xs);
    line-height: 1;
    white-space: nowrap;
  }
  .changelog-link:hover { text-decoration: underline; }
  .settings-subheading {
    margin: 1rem 0 0.35rem;
    font-size: var(--font-size-sm);
    font-weight: 600;
  }
  .warn-hint { color: var(--warn); }
  .lan-password-form {
    grid-template-columns: repeat(2, minmax(0, var(--settings-field-max))) auto;
    justify-content: start;
  }
  .lan-password-form-reauth {
    grid-template-columns: repeat(3, minmax(0, calc((var(--settings-field-max) - var(--space-2)) / 2))) auto;
    justify-content: start;
  }
  .lan-url-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 0.35rem;
  }
  .lan-url-list code {
    font-family: var(--mono);
    font-size: var(--font-size-sm);
  }
  @media (max-width: 720px) {
    .lan-password-form {
      grid-template-columns: 1fr;
    }
  }
</style>
