<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import {
    appAutostartEnabled,
    appAutostartScript,
    appAutostartSource,
    appAutostartTitle,
    dash,
    setAppAutostart,
    startBlockReason,
    startWarnReason,
    systemAutostartEnabled,
  } from "$lib/dashboard.svelte";
  import { openPath } from "$lib/api";
  import {
    allScripts,
    anyOpenInEnabled,
    defaultAutostartScript,
    desktopOs,
    displayPorts,
    formatUptime,
    healthLabel,
    isJsLike,
    openInEnabled,
    partDatabases,
    partTitle,
    roleLabel,
    runnableScripts,
    runExitLabel,
    scriptLabel,
    scriptSourceDiffers,
    shortPath,
    timeAgo,
    warningsForPart,
    warningsForRun,
    scriptEachKey,
  } from "$lib/format";
  import { i18n, t } from "$lib/i18n.svelte";
  import {
    closePanel,
    isPending,
    latestRun,
    restorePanelFocus,
    restartScript,
    runningFor,
    runState,
    selectPart,
    startScript,
    stopScript,
  } from "$lib/runs.svelte";
  import type { ProjectPart } from "$lib/types";
  import Icon from "./Icon.svelte";
  import PortChips from "./PortChips.svelte";
  import LogViewer from "./LogViewer.svelte";
  import WarningList from "./WarningList.svelte";
  import DepsInstall from "./DepsInstall.svelte";
  import DatabaseList from "./DatabaseList.svelte";
  import { nextTabIndex } from "$lib/tabKeyboard";
  import { tools } from "$lib/tools.svelte";
  import ResourceChip from "./ResourceChip.svelte";
  import { runMetrics } from "$lib/metrics.svelte";

  let { part }: { part: ProjectPart | null } = $props();

  const locale = $derived(i18n.locale);
  const systemOn = $derived(systemAutostartEnabled());
  const canAutostart = $derived(runnableScripts(part).length > 0);
  const autoOn = $derived(part ? appAutostartEnabled(part.id) : false);
  const autoTitle = $derived(appAutostartTitle());
  const scripts = $derived(allScripts(part));
  const autostartCandidates = $derived(runnableScripts(part));
  const autoScript = $derived.by(() => {
    if (!part || !canAutostart) return null;
    const saved = appAutostartScript(part.id);
    const savedSource = appAutostartSource(part.id);
    // A known saved source is authoritative: never fall back to a same-name
    // script from another plugin (it may be missing or blocked). Legacy
    // source-less entries keep the historical name-only pick.
    const savedCandidate = saved
      ? autostartCandidates.find(
          (script) =>
            script.name === saved && (savedSource == null || script.source === savedSource),
        )
      : null;
    return savedCandidate ?? defaultAutostartScript(part) ?? autostartCandidates[0] ?? null;
  });
  let tab = $state<"details" | "logs">("details");
  let detailsTab = $state<HTMLButtonElement | undefined>(undefined);
  let logsTab = $state<HTMLButtonElement | undefined>(undefined);

  function onTabKeyDown(event: KeyboardEvent) {
    const tabs = ["details", "logs"] as const;
    const next = nextTabIndex(event.key, tabs.indexOf(tab), tabs.length);
    if (next < 0) return;
    event.preventDefault();
    tab = tabs[next];
    void tick().then(() => {
      (next === 0 ? detailsTab : logsTab)?.focus();
    });
  }
  let closeButton = $state<HTMLButtonElement | undefined>(undefined);
  let seenPartId: string | null = null;

  onMount(() => {
    closeButton?.focus();
  });

  onDestroy(() => {
    // Safety net for unmount paths that bypass closePanel (e.g. the layout
    // switching to the mobile shell); closePanel itself already restores
    // focus on the X / Escape / toggle paths, making this a no-op there.
    restorePanelFocus();
  });

  $effect(() => {
    const partId = part?.id ?? null;
    if (!partId) {
      tab = "details";
      seenPartId = null;
      return;
    }
    // Reset to Details when the shown part changes while the panel stays open.
    if (seenPartId !== null && seenPartId !== partId) tab = "details";
    seenPartId = partId;
  });

  const scriptName = $derived.by(() => {
    if (!part) return null;
    if (runState.selectedScript && scripts.some((item) => item.name === runState.selectedScript)) {
      return runState.selectedScript;
    }
    return runningFor(part.id)?.script ?? scripts[0]?.name ?? null;
  });

  const selectedScript = $derived(
    scripts.find(
      (item) =>
        item.name === scriptName &&
        (runState.selectedSource == null ||
          item.source == null ||
          item.source === runState.selectedSource),
    ) ??
      scripts.find((item) => item.name === scriptName) ??
      null,
  );
  const scriptSource = $derived(selectedScript?.source ?? runState.selectedSource ?? null);

  const current = $derived.by(() => {
    if (!part) return null;
    return (
      (scriptName ? runningFor(part.id, scriptName, scriptSource) : null) ??
      (runState.selectedId ? (runState.runs.find((run) => run.id === runState.selectedId) ?? null) : null) ??
      latestRun(part.id, scriptName, scriptSource) ??
      null
    );
  });

  const live = $derived(part && scriptName ? runningFor(part.id, scriptName, scriptSource) : undefined);
  const pending = $derived(
    part && scriptName ? isPending(part.id, scriptName, scriptSource) : false,
  );
  const startBlocked = $derived(
    part && scriptName && !live ? startBlockReason(part.id, scriptName, undefined, scriptSource) : null,
  );
  const startWarned = $derived(
    part && scriptName && !live ? startWarnReason(part.id, scriptName, scriptSource) : null,
  );
  const ports = $derived(part ? displayPorts(part, runState.runs) : []);
  const databases = $derived(part ? partDatabases(part) : []);
  const health = $derived(live?.health ?? current?.health);
  const expected = $derived(!live);
  const warnings = $derived(
    part
      ? (live || current
          ? warningsForRun(live ?? current, [...(runState.warnings ?? []), ...(dash.warnings ?? [])])
          : warningsForPart(part.id, runState.runs, [...(runState.warnings ?? []), ...(dash.warnings ?? [])]))
      : [],
  );
  const missingDeps = $derived(part ? isJsLike(part.kind) && !part.nodeModules : false);
  const pm = $derived(part?.packageManager || "npm");
  const commandPreview = $derived(
    selectedScript
      ? selectedScript.command || t("script.command", { pm, name: selectedScript.name })
      : "",
  );
  const cwdPreview = $derived(selectedScript?.cwd || part?.path || "");
  const sourceHint = $derived(
    selectedScript?.source === "ahk"
      ? selectedScript.sourceName || "AutoHotkey"
      : selectedScript?.source === "python"
        ? selectedScript.sourceName || t("script.python")
        : selectedScript && scriptSourceDiffers(selectedScript)
          ? t("script.viaRoot", { name: selectedScript.sourceName || t("script.workspace") })
          : null,
  );
  const os = $derived(desktopOs());
  const explorerLabel = $derived(
    os === "windows" ? t("panel.explorer.windows") : os === "mac" ? t("panel.explorer.mac") : t("panel.explorer.linux"),
  );
  const explorerTitle = $derived(
    os === "windows" ? t("panel.explorerTitle.windows") : os === "mac" ? t("panel.explorerTitle.mac") : t("panel.explorerTitle.linux"),
  );
  const showOpenIn = $derived(anyOpenInEnabled(dash.config));
  const showTerminal = $derived(openInEnabled(dash.config, "terminal"));
  const showVscode = $derived(openInEnabled(dash.config, "vscode"));
  const showCursor = $derived(openInEnabled(dash.config, "cursor"));
  const showExplorer = $derived(openInEnabled(dash.config, "explorer"));

  let opening = $state<string | null>(null);

  async function openWith(kind: "terminal" | "vscode" | "cursor" | "explorer") {
    if (!part) return;
    opening = kind;
    dash.error = null;
    try {
      await openPath(kind, part.path);
    } catch (err: unknown) {
      dash.error = err instanceof Error ? err.message : t("panel.openFailed");
    } finally {
      opening = null;
    }
  }

  function statusLabel(run: typeof current): string {
    if (!run) return t("panel.status.idle");
    if (run.status === "running") return t("panel.status.running");
    return runExitLabel(run, t);
  }
</script>

<aside class="control-panel" aria-labelledby="control-panel-title" data-locale={locale}>
  <header class="panel-head">
    <div>
      {#if part}
        <div class="title-row">
          <span class="badge role role-{part.role}">{roleLabel(part.role)}</span>
          <h2 id="control-panel-title" title={part.name}>{partTitle(part)}</h2>
        </div>
        <p class="path" title={part.path}>{shortPath(part.path)}</p>
      {:else}
        <h2 id="control-panel-title">{t("panel.title")}</h2>
        <p class="path">{t("panel.pick")}</p>
      {/if}
    </div>
    <button bind:this={closeButton} class="icon-btn ghost" type="button" onclick={closePanel} title={t("panel.close")} aria-label={t("panel.close")}>
      <Icon name="close" />
    </button>
  </header>

  {#if !part}
    <div class="panel-empty">
      <p>{t("panel.empty")}</p>
    </div>
  {:else}
    <div class="panel-tabs" role="tablist">
      <button
        bind:this={detailsTab}
        id="control-panel-tab-details"
        tabindex={tab === "details" ? 0 : -1}
        class="panel-tab"
        class:active={tab === "details"}
        type="button"
        role="tab"
        aria-selected={tab === "details"}
        aria-controls="control-panel-panel-details"
        onkeydown={onTabKeyDown}
        onclick={() => (tab = "details")}
      >
        {t("panel.tab.details")}
      </button>
      <button
        bind:this={logsTab}
        id="control-panel-tab-logs"
        tabindex={tab === "logs" ? 0 : -1}
        class="panel-tab"
        class:active={tab === "logs"}
        type="button"
        role="tab"
        aria-selected={tab === "logs"}
        aria-controls="control-panel-panel-logs"
        onkeydown={onTabKeyDown}
        onclick={() => (tab = "logs")}
      >
        {t("panel.tab.logs")}
      </button>
    </div>

    {#if tab === "details"}
      <div class="panel-body" role="tabpanel" id="control-panel-panel-details" aria-labelledby="control-panel-tab-details">
        <div class="panel-meta">
          {#if part.version}<span class="badge quiet">v{part.version}</span>{/if}
          {#if part.framework}<span class="badge framework">{part.framework}</span>{/if}
          {#if part.git}
            <span class="git">
              <span class="dot {part.git.dirty ? 'dirty' : 'clean'}"></span>
              {part.git.branch}
            </span>
          {/if}
          <span class="build" class:ok={part.build?.built} title={part.build?.stale ? t("build.stale") : undefined}>
            {part.build?.built ? t("build.ready", { time: timeAgo(part.build.lastBuiltAt, t) }) : t("build.missing")}
            {#if part.build?.built && part.build.stale} · {t("build.stale")}{/if}
          </span>
        </div>

        {#if warnings.length}
          <section class="panel-section">
            <h3>{t("panel.warnings")}</h3>
            <WarningList {warnings} flat />
          </section>
        {/if}

        <section class="panel-section">
          <h3>{t("panel.status")}</h3>
          <p class="panel-run-status">
            <span class="log-status status-{current?.status ?? 'idle'}">{statusLabel(current)}</span>
          </p>
          <dl class="panel-status">
            <div class="panel-status-row">
              <dt>{t("panel.ports")}</dt>
              <dd><PortChips {ports} health={health ?? null} {expected} {part} script={scriptName} /></dd>
            </div>
            <div class="panel-status-row">
              <dt>{t("overview.col.health")}</dt>
              <dd>
                <span class="health health-{health?.status ?? 'unknown'}" title={health?.url ?? ""}>
                  {healthLabel(health, t)}
                </span>
              </dd>
            </div>
            {#if current?.pid}
              <div class="panel-status-row">
                <dt>{t("overview.col.pid")}</dt>
                <dd><span class="muted">{current.pid}</span></dd>
              </div>
            {/if}
            {#if current?.status === "running"}
              <div class="panel-status-row">
                <dt>{t("overview.col.uptime")}</dt>
                <dd><span class="muted">{formatUptime(current.startedAt)}</span></dd>
              </div>
              <div class="panel-status-row">
                <dt>{t("overview.resources")}</dt>
                <dd><ResourceChip usage={runMetrics(current.id)} /></dd>
              </div>
            {/if}
          </dl>
        </section>

        <section class="panel-section">
          <h3>{t("panel.scripts")}</h3>
          {#if !scripts.length}
            <p class="hint">{t("script.noneHint")}</p>
          {:else}
            <label class="script-picker">
              <span>{t("script.label")}</span>
              <select
                value={selectedScript ? scriptEachKey(selectedScript) : ""}
                onchange={(event) => {
                  const key = (event.currentTarget as HTMLSelectElement).value;
                  const picked = scripts.find((script) => scriptEachKey(script) === key);
                  if (picked) selectPart(part.id, picked.name, true, picked.source);
                }}
              >
                {#each scripts as script (scriptEachKey(script))}
                  <option value={scriptEachKey(script)}>
                    {scriptLabel(script)}{#if script.source === "python"} · {t("script.python")}{/if}
                  </option>
                {/each}
              </select>
            </label>
            {#if selectedScript}
              <div class="command-preview">
                <div class="preview-field">
                  <span class="preview-label">{t("script.commandLabel")}</span>
                  <pre class="preview-command"><code>{commandPreview}</code></pre>
                </div>
                <div class="preview-field">
                  <span class="preview-label">{t("script.cwdLabel")}</span>
                  <code class="preview-cwd" title={cwdPreview}>{cwdPreview}</code>
                </div>
                {#if sourceHint}
                  <div class="preview-field">
                    <span class="preview-label">{t("script.sourceLabel")}</span>
                    <span class="preview-source">{sourceHint}</span>
                  </div>
                {/if}
              </div>
            {/if}
            {#if startBlocked}
              <p class="hint">{startBlocked}</p>
            {:else if startWarned}
              <p class="hint">{startWarned}</p>
            {/if}
            <div class="panel-actions">
              {#if live}
                <button
                  class="btn danger"
                  type="button"
                  disabled={pending}
                  onclick={() => scriptName && stopScript(part.id, scriptName, scriptSource)}
                >
                  <Icon name="stop" size={12} /> {pending ? t("script.stopping") : t("script.stop")}
                </button>
                <span title={startBlocked ?? t("script.restart")}>
                  <button
                    class="btn"
                    type="button"
                    disabled={pending || Boolean(startBlocked)}
                    title={startBlocked ?? t("script.restart")}
                    onclick={() => scriptName && restartScript(part.id, scriptName, dash.groups, scriptSource)}
                  >
                    <Icon name="restart" size={14} /> {pending ? t("script.restarting") : t("script.restart")}
                  </button>
                </span>
              {:else}
                <span title={startBlocked ?? t("script.start")}>
                  <button
                    class="btn primary"
                    type="button"
                    disabled={pending || !scriptName || Boolean(startBlocked)}
                    title={startBlocked ?? t("script.start")}
                    onclick={() => scriptName && startScript(part.id, scriptName, dash.groups, scriptSource)}
                  >
                    <Icon name="play" size={12} /> {pending ? t("script.starting") : t("script.start")}
                  </button>
                </span>
              {/if}
            </div>
          {/if}
        </section>

        {#if missingDeps}
          <section class="panel-section">
            <h3>{t("deps.status")}</h3>
            <DepsInstall {part} variant="panel" />
          </section>
        {/if}

        {#if databases.length}
          <section class="panel-section">
            <h3>{t("panel.databases")}</h3>
            <DatabaseList {databases} variant="panel" />
          </section>
        {/if}

        {#if canAutostart}
          <section class="panel-section" data-autostart-section>
            <h3>{t("panel.autostart")}</h3>
            <label class="panel-autostart" class:off={!systemOn} title={autoTitle}>
              <input
                type="checkbox"
                checked={autoOn}
                disabled={!systemOn || !part}
                aria-label={t("autostart.appFull")}
                aria-describedby={!systemOn ? "autostart-disabled-hint" : undefined}
                onchange={(event) =>
                  part &&
                  setAppAutostart(
                    part.id,
                    event.currentTarget.checked,
                    autoScript?.name ?? undefined,
                    autoScript?.source ?? undefined,
                  )}
              />
              {t("autostart.appFull")}
            </label>
            {#if !systemOn}
              <p class="hint autostart-hint" id="autostart-disabled-hint">{t("autostart.disabled")}</p>
            {/if}
            {#if autoOn && autostartCandidates.length}
              <label class="script-picker autostart-script">
                <span>{t("autostart.script")}</span>
                <select
                  value={autoScript ? scriptEachKey(autoScript) : ""}
                  disabled={!systemOn || !part}
                  aria-label={t("autostart.script")}
                  onchange={(event) => {
                    if (!part) return;
                    const key = (event.currentTarget as HTMLSelectElement).value;
                    const picked = autostartCandidates.find(
                      (script) => scriptEachKey(script) === key,
                    );
                    if (picked) setAppAutostart(part.id, true, picked.name, picked.source);
                  }}
                >
                  {#each autostartCandidates as script (scriptEachKey(script))}
                    <option value={scriptEachKey(script)}>
                      {scriptLabel(script)}{#if script.source === "python"} · {t("script.python")}{/if}
                    </option>
                  {/each}
                </select>
              </label>
            {/if}
          </section>
        {/if}
      </div>
    {:else}
      <div class="panel-body panel-logs-tab" role="tabpanel" id="control-panel-panel-logs" aria-labelledby="control-panel-tab-logs">
        <LogViewer runId={current?.id ?? null} />
      </div>
    {/if}

    {#if showOpenIn}
      <footer class="panel-footer">
        <div class="open-actions">
          {#if showTerminal}
            <button
              class="btn"
              type="button"
              disabled={opening !== null}
              title={t("panel.terminalTitle")}
              onclick={() => openWith("terminal")}
            >
              <Icon name="terminal" size={14} />
              {opening === "terminal" ? t("panel.opening") : t("panel.terminal")}
            </button>
          {/if}
          {#if showVscode}
            <button
              class="btn"
              type="button"
              disabled={opening !== null || tools.vscodeInstalled === false}
              title={tools.vscodeInstalled === false ? t("panel.vscodeMissing") : t("panel.vscodeTitle")}
              onclick={() => openWith("vscode")}
            >
              <Icon name="code" size={14} />
              {opening === "vscode" ? t("panel.opening") : "VS Code"}
            </button>
          {/if}
          {#if showCursor}
            <button
              class="btn"
              type="button"
              disabled={opening !== null || tools.cursorInstalled === false}
              title={tools.cursorInstalled === false ? t("panel.cursorMissing") : t("panel.cursorTitle")}
              onclick={() => openWith("cursor")}
            >
              <Icon name="cursor" size={14} />
              {opening === "cursor" ? t("panel.opening") : t("panel.cursor")}
            </button>
          {/if}
          {#if showExplorer}
            <button
              class="btn"
              type="button"
              disabled={opening !== null}
              title={explorerTitle}
              onclick={() => openWith("explorer")}
            >
              <Icon name="folder" size={14} />
              {opening === "explorer" ? t("panel.opening") : explorerLabel}
            </button>
          {/if}
        </div>
      </footer>
    {/if}
  {/if}
</aside>

<style>
  .panel-autostart {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    margin: 0;
    font-size: var(--font-size-sm);
    cursor: pointer;
    user-select: none;
  }
  .panel-autostart input {
    margin: 0;
    accent-color: var(--accent);
  }
  .panel-autostart.off {
    opacity: 0.55;
    cursor: not-allowed;
  }
  .autostart-script {
    margin-top: 0.55rem;
  }
  .autostart-hint {
    margin: 6px 0 0;
    font-size: var(--font-size-sm);
  }
  .panel-run-status {
    margin: 0 0 8px;
  }
  .panel-tabs {
    display: flex;
    gap: 0;
    margin: 0 16px;
    border-bottom: 1px solid var(--line);
    flex: 0 0 auto;
  }
  .panel-tab {
    appearance: none;
    background: transparent;
    border: 0;
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
    padding: 8px 12px;
    color: var(--muted);
    font: inherit;
    font-size: var(--font-size-sm);
    font-weight: 650;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    cursor: pointer;
  }
  .panel-tab.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .panel-tab:hover:not(.active) {
    color: var(--text);
    background: transparent;
  }
  .panel-body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    padding-top: 12px;
  }
  .panel-logs-tab {
    display: flex;
    flex-direction: column;
    padding: 0;
    background: var(--surface-code);
  }
  .panel-section {
    margin: 0 16px 14px;
  }
  .panel-section h3 {
    margin: 0 0 8px;
    font-size: var(--font-size-xs);
    font-weight: 650;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .command-preview {
    margin: 8px 0;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    background: var(--surface-code);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .preview-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .preview-label {
    font-size: var(--font-size-xs);
    font-weight: 650;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .preview-command {
    margin: 0;
    padding: 0;
    background: transparent;
    overflow-x: auto;
    overscroll-behavior: contain;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .preview-command code,
  .preview-cwd {
    font-family: var(--mono, ui-monospace, SFMono-Regular, Menlo, Consolas, monospace);
    font-size: var(--font-size-sm);
  }
  .preview-cwd {
    display: block;
    overflow-wrap: anywhere;
  }
  .preview-source { font-size: var(--font-size-sm); color: var(--text); }
  .panel-footer {
    flex: 0 0 auto;
    margin-top: auto;
    padding: 12px 16px 16px;
    border-top: 1px solid var(--line);
    background: var(--surface-panel);
  }
</style>
