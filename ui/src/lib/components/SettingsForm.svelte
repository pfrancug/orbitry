<script lang="ts">
  import { addPattern, addRoot, browseFolder, clearLanPassword, clearMcpToken, dash, regenerateMcpToken, removePattern, removeRoot, setAhkPlugin, setAutoCheckUpdates, setConfigBridge, setLanAccess, setLanPassword, setLogLimitMb, addIgnoredProject, removeIgnoredProject, setDesktopNotifications, setMcpEnabled, setModelsIncludeDocs, setOpenInTarget, setStartWithSystem } from "$lib/dashboard.svelte";
  import { logout } from "$lib/api";
  import { desktopOs, formatCheckedAt, pathsEqual, resolveOpenIn, shortPath } from "$lib/format";
  import { i18n, setLocale, t, type Locale } from "$lib/i18n.svelte";
  import { checkForUpdate, installUpdate, update } from "$lib/update.svelte";
  import type { ConfigBridgeMode, OpenInKind, ScriptKind, ScriptScope } from "$lib/types";
  import Icon from "./Icon.svelte";

  const CHANGELOG_URL = "https://github.com/pfrancug/orbitry/blob/main/CHANGELOG.md";

  type SettingsCategory = "general" | "network" | "appearance" | "openin" | "scanning" | "plugins" | "about";

  const locale = $derived(i18n.locale);

  let category = $state<SettingsCategory>("general");
  let kind = $state<ScriptKind>("dev");
  let scope = $state<ScriptScope>("shared");
  let pattern = $state("");
  let ignoreDraft = $state("");
  let lanPasswordDraft = $state("");
  let lanPasswordConfirm = $state("");
  let mcpCopied = $state(false);

  const mcpUrl = $derived(dash.config?.mcpUrl ?? `http://127.0.0.1/mcp`);
  const mcpSnippet = $derived(
    dash.config?.mcpToken
      ? JSON.stringify(
          {
            mcpServers: {
              orbitry: {
                url: mcpUrl,
                headers: { Authorization: `Bearer ${dash.config.mcpToken}` },
              },
            },
          },
          null,
          2,
        )
      : JSON.stringify(
          {
            mcpServers: {
              orbitry: {
                url: mcpUrl,
              },
            },
          },
          null,
          2,
        ),
  );
  const mcpStdioSnippet = $derived(
    JSON.stringify(
      {
        mcpServers: {
          orbitry: {
            command: "orbitry",
            args: ["mcp"],
          },
        },
      },
      null,
      2,
    ),
  );

  async function copyText(value: string) {
    try {
      await navigator.clipboard.writeText(value);
      mcpCopied = true;
      setTimeout(() => {
        mcpCopied = false;
      }, 1500);
    } catch {
      dash.error = t("settings.plugin.mcp.copyFailed");
    }
  }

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
    if (lanPasswordDraft !== lanPasswordConfirm) {
      dash.error = t("settings.network.passwordMismatch");
      return;
    }
    await setLanPassword(lanPasswordDraft);
    lanPasswordDraft = "";
    lanPasswordConfirm = "";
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

    <div class="settings-panels">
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
          {#if dash.config.lanRestartRequired}
            <p class="hint warn-hint">{t("settings.network.restartRequired")}</p>
          {/if}
          <p class="hint">{t("settings.network.firewallHint")}</p>

          <h3 class="settings-subheading">{t("settings.network.password")}</h3>
          <p class="hint">
            {dash.config.lanPasswordSet ? t("settings.network.passwordSet") : t("settings.network.passwordUnset")}
          </p>
          <form class="root-form lan-password-form" onsubmit={saveLanPassword}>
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
              <button class="btn ghost" type="button" disabled={dash.saving} onclick={() => clearLanPassword()}>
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
        </section>
      {:else if category === "plugins"}
        <section class="settings-card">
          <h2 class="settings-heading">{t("settings.plugins.title")}</h2>
          <p class="settings-hint">{t("settings.plugins.intro")}</p>
        </section>

        <section class="settings-card plugin-card" data-plugin="nodejs">
          <header class="plugin-head">
            <span class="plugin-icon" aria-hidden="true"><Icon name="code" size={16} /></span>
            <div class="plugin-title">
              <h2 class="settings-heading">{t("settings.plugin.node")}</h2>
              <span
                class="plugin-status"
                class:ok={dash.config.bridgeStatus?.available}
                class:off={(dash.config.configBridge ?? "on") === "off" || dash.config.bridgeStatus?.state === "disabled"}
              >
                {dash.config.bridgeStatus?.label
                  ?? ((dash.config.configBridge ?? "on") === "off" ? t("settings.bridgeOff") : t("settings.bridgeUnknown"))}
              </span>
            </div>
          </header>
          {#if dash.config.bridgeStatus?.state === "node-missing"}
            <p class="plugin-reason">{t("settings.nodeMissing")}</p>
          {:else if dash.config.bridgeStatus?.state === "plugin-missing"}
            <p class="plugin-reason">{t("settings.pluginMissing")}</p>
          {:else if dash.config.bridgeStatus?.error}
            <p class="plugin-reason">{dash.config.bridgeStatus.error}</p>
          {:else if dash.config.bridgeStatus?.nodeVersion}
            <p class="plugin-reason muted">Node {dash.config.bridgeStatus.nodeVersion}{dash.config.bridgeStatus.nodePath ? ` · ${dash.config.bridgeStatus.nodePath}` : ""}</p>
          {/if}
          <div class="plugin-chips">
            <span class="chip quiet">Vite</span>
            <span class="chip quiet">Next</span>
            <span class="chip quiet">Astro</span>
          </div>
          <ul class="plugin-reads">
            <li>{t("settings.plugin.node.reads.ports")}</li>
            <li>{t("settings.plugin.node.reads.scripts")}</li>
          </ul>
          <label class="check-row autostart-row">
            <input
              type="checkbox"
              checked={(dash.config.configBridge ?? "on") !== "off"}
              disabled={dash.saving}
              onchange={(event) =>
                setConfigBridge((event.currentTarget.checked ? "on" : "off") as ConfigBridgeMode)}
            />
            {t("settings.plugin.node.enable")}
          </label>
        </section>

        <section class="settings-card plugin-card" data-plugin="ahk">
          <header class="plugin-head">
            <span class="plugin-icon" aria-hidden="true"><Icon name="terminal" size={16} /></span>
            <div class="plugin-title">
              <h2 class="settings-heading">{t("settings.plugin.ahk")}</h2>
              <span
                class="plugin-status"
                class:ok={dash.config.ahkStatus?.available}
                class:off={!dash.config.ahkStatus?.available}
              >
                {dash.config.ahkStatus?.label ?? t("settings.bridgeUnknown")}
              </span>
            </div>
          </header>
          {#if dash.config.ahkStatus?.reason}
            <p class="plugin-reason">{dash.config.ahkStatus.reason}</p>
          {/if}
          <ul class="plugin-versions">
            {#each (dash.config.ahkStatus?.interpreters?.length
              ? dash.config.ahkStatus.interpreters
              : [{ version: "v1", installed: false }, { version: "v2", installed: false }]) as item (item.version)}
              {@const installed = item.installed === true || (item.installed == null && Boolean(item.path))}
              <li class:missing={!installed}>
                <strong>AutoHotkey {item.version}</strong>
                {#if installed}
                  <span>{t("settings.plugin.ahk.installed")}</span>
                  {#if item.path}
                    <code title={item.path}>{item.path}</code>
                  {/if}
                {:else}
                  <span>{t("settings.plugin.ahk.notInstalled")}</span>
                {/if}
              </li>
            {/each}
          </ul>
          <ul class="plugin-reads">
            <li>{t("settings.plugin.ahk.reads.scripts")}</li>
            <li>{t("settings.plugin.ahk.reads.run")}</li>
          </ul>
          <label class="check-row autostart-row" title={dash.config.ahkStatus?.windows === false ? (dash.config.ahkStatus?.reason ?? undefined) : undefined}>
            <input
              type="checkbox"
              checked={dash.config.ahkPlugin !== false}
              disabled={dash.saving || dash.config.ahkStatus?.windows === false}
              onchange={(event) => setAhkPlugin(event.currentTarget.checked)}
            />
            {t("settings.plugin.ahk.enable")}
          </label>
        </section>

        <section class="settings-card plugin-card" data-plugin="mcp">
          <header class="plugin-head">
            <span class="plugin-icon" aria-hidden="true"><Icon name="code" size={16} /></span>
            <div class="plugin-title">
              <h2 class="settings-heading">{t("settings.plugin.mcp")}</h2>
              <span class="plugin-status" class:ok={dash.config.mcpEnabled === true} class:off={dash.config.mcpEnabled !== true}>
                {dash.config.mcpEnabled ? t("settings.plugin.mcp.on") : t("settings.plugin.mcp.off")}
              </span>
            </div>
          </header>
          <p class="plugin-reason muted">{t("settings.plugin.mcp.hint")}</p>
          <label class="check-row autostart-row">
            <input
              type="checkbox"
              checked={dash.config.mcpEnabled === true}
              disabled={dash.saving}
              onchange={(event) => setMcpEnabled(event.currentTarget.checked)}
            />
            {t("settings.plugin.mcp.enable")}
          </label>
          {#if dash.config.mcpEnabled}
            <h3 class="settings-subheading">{t("settings.plugin.mcp.url")}</h3>
            <div class="root-form">
              <code class="mcp-url">{mcpUrl}</code>
              <button type="button" class="btn ghost" disabled={dash.saving} onclick={() => copyText(mcpUrl)}>
                {mcpCopied ? t("settings.plugin.mcp.copied") : t("settings.plugin.mcp.copy")}
              </button>
            </div>
            <p class="hint">{t("settings.plugin.mcp.authHint")}</p>
            <h3 class="settings-subheading">{t("settings.plugin.mcp.token")}</h3>
            <p class="hint">
              {dash.config.mcpTokenSet ? t("settings.plugin.mcp.tokenSet") : t("settings.plugin.mcp.tokenUnset")}
            </p>
            {#if dash.config.mcpToken}
              <p class="hint warn-hint">{t("settings.plugin.mcp.tokenOnce")}</p>
              <code class="mcp-token">{dash.config.mcpToken}</code>
            {/if}
            <div class="page-actions" style="margin-top: 0.55rem;">
              <button class="btn ghost" type="button" disabled={dash.saving} onclick={() => regenerateMcpToken()}>
                {dash.config.mcpTokenSet ? t("settings.plugin.mcp.tokenRegen") : t("settings.plugin.mcp.tokenGenerate")}
              </button>
              {#if dash.config.mcpTokenSet}
                <button class="btn ghost" type="button" disabled={dash.saving} onclick={() => clearMcpToken()}>
                  {t("settings.plugin.mcp.tokenClear")}
                </button>
              {/if}
            </div>
            <h3 class="settings-subheading">{t("settings.plugin.mcp.clientConfig")}</h3>
            <p class="hint">{t("settings.plugin.mcp.clientConfigHint")}</p>
            <pre class="mcp-snippet">{mcpSnippet}</pre>
            <button type="button" class="btn ghost" disabled={dash.saving} onclick={() => copyText(mcpSnippet)}>
              {t("settings.plugin.mcp.copyConfig")}
            </button>
            <h3 class="settings-subheading">{t("settings.plugin.mcp.stdio")}</h3>
            <p class="hint">{t("settings.plugin.mcp.stdioHint")}</p>
            <pre class="mcp-snippet">{mcpStdioSnippet}</pre>
            <button type="button" class="btn ghost" disabled={dash.saving} onclick={() => copyText(mcpStdioSnippet)}>
              {t("settings.plugin.mcp.copyConfig")}
            </button>
          {/if}
        </section>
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
    border-radius: var(--radius, 8px);
    background: transparent;
    color: var(--muted);
    font-size: 12.5px;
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
  .plugin-card .settings-heading {
    margin: 0;
  }
  .plugin-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-bottom: 0.55rem;
  }
  .plugin-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 1.7rem;
    height: 1.7rem;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: rgba(255, 255, 255, 0.03);
    color: var(--muted);
    flex: none;
  }
  .plugin-title {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .plugin-status {
    font-size: 11.5px;
    color: var(--muted);
    font-weight: 550;
  }
  .plugin-status.ok { color: #86efac; }
  .plugin-status.off { color: var(--muted); }
  .plugin-reason {
    margin: 0 0 0.55rem;
    font-size: 12px;
    color: var(--muted);
  }
  .plugin-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0 0 0.55rem;
  }
  .plugin-reads {
    margin: 0 0 0.75rem;
    padding-left: 1.1rem;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.45;
  }
  .plugin-reads code {
    font-family: var(--mono);
    font-size: 11px;
    color: var(--text);
  }
  .plugin-versions {
    list-style: none;
    margin: 0 0 0.65rem;
    padding: 0;
    display: grid;
    gap: 0.35rem;
  }
  .plugin-versions li {
    display: grid;
    gap: 1px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.4;
  }
  .plugin-versions li strong {
    color: var(--text);
    font-weight: 600;
  }
  .plugin-versions li.missing strong {
    color: var(--muted);
  }
  .plugin-versions code {
    font-family: var(--mono);
    font-size: 11px;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .check-row {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    margin: 0.65rem 0 0.85rem;
    font-size: 0.88rem;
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
  .bridge-reads { margin-top: -0.35rem; }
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
    font-size: 0.88rem;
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
    grid-template-columns: 1fr 1fr auto;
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
    font-size: 12px;
  }
  .mcp-url,
  .mcp-token {
    display: block;
    font-family: var(--mono);
    font-size: 12px;
    word-break: break-all;
    margin: 0.35rem 0;
  }
  .mcp-snippet {
    margin: 0.35rem 0 0.55rem;
    padding: 0.65rem 0.75rem;
    border: 1px solid var(--line);
    border-radius: var(--radius, 8px);
    background: rgba(255, 255, 255, 0.03);
    font-family: var(--mono);
    font-size: 11.5px;
    line-height: 1.45;
    overflow-x: auto;
    white-space: pre;
  }
  @media (max-width: 720px) {
    .lan-password-form {
      grid-template-columns: 1fr;
    }
  }
</style>
