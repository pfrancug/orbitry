<script lang="ts">
  import { tick } from "svelte";
  import { t } from "$lib/i18n.svelte";
  import type { AhkStatus, BridgeStatus, PluginStatus } from "$lib/types";
  import Icon from "../Icon.svelte";
  import ahkSvg from "./brand/ahk.svg?raw";
  import dockerSvg from "./brand/docker.svg?raw";
  import goSvg from "./brand/go.svg?raw";
  import nodeSvg from "./brand/node.svg?raw";
  import pythonSvg from "./brand/python.svg?raw";
  import rustSvg from "./brand/rust.svg?raw";
  import swiftSvg from "./brand/swift.svg?raw";

  const brandSvgs: Record<string, string> = {
    ahk: ahkSvg,
    node: nodeSvg,
    rust: rustSvg,
    python: pythonSvg,
    docker: dockerSvg,
    swift: swiftSvg,
    go: goSvg,
  };
  const monograms: Record<string, string> = {
    ahk: "Ah",
    node: "No",
    rust: "Rs",
    python: "Py",
    docker: "Do",
    swift: "Sw",
    go: "Go",
  };

  let {
    uiId,
    headingKey,
    purposeKey,
    enableKey,
    officialUrl = null,
    entry = null,
    bridge = null,
    ahkStatus = null,
    enabled,
    saving,
    scanning = false,
    onToggle,
  }: {
    uiId: string;
    headingKey: string;
    purposeKey: string;
    enableKey: string;
    officialUrl?: string | null;
    entry?: PluginStatus | null;
    /** Node.js card only: live status of the config-file port reading, which
     *  rides the same single switch. No separate control. */
    bridge?: { status: BridgeStatus | null } | null;
    ahkStatus?: AhkStatus | null;
    enabled: boolean;
    saving: boolean;
    /** A project scan is running: every switch is locked and writes nothing. */
    scanning?: boolean;
    onToggle: (enabled: boolean) => void;
  } = $props();

  const isNode = $derived(uiId === "node");
  const isAhk = $derived(uiId === "ahk");
  const isDocker = $derived(uiId === "docker");
  const isSwift = $derived(uiId === "swift");
  const brandSvg = $derived(brandSvgs[uiId] ?? null);
  const monogram = $derived(monograms[uiId] ?? "");

  let expanded = $state(false);
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let layerEl = $state<HTMLDivElement | null>(null);
  const modalTitleId = $derived(`${uiId}-details-title`);

  const runtime = $derived(entry?.runtime ?? null);
  const legacyWindowsOnly = $derived(
    isAhk && (ahkStatus?.windows === false || ahkStatus?.state === "windows-only"),
  );
  const windowsOnly = $derived(
    runtime?.detail === "windows-only" || legacyWindowsOnly || entry?.state === "windows-only",
  );

  // Node.js is missing on this machine: the single switch stays disabled and
  // the reason is stated in plain words under it.
  const nodeMissing = $derived(
    isNode && (bridge?.status?.state === "node-missing" || (runtime != null && runtime.found === false)),
  );

  // A running scan locks every switch, uniformly across all cards. It is the
  // first reason, because it applies while it lasts regardless of platform.
  const scanLocked = $derived(scanning === true);

  // One disabled treatment for every card: a short reason on the foot rail.
  // Only the scan lock, a platform mismatch, or a mandatory missing runtime
  // blocks the switch; an optional tool that is merely absent is reported in
  // the runtime line, so the plugin can still be enabled ahead of the install.
  const disabledReason = $derived(
    scanLocked
      ? t("settings.plugin.reason.scanning")
      : windowsOnly
        ? t("settings.plugin.reason.windowsOnly")
        : nodeMissing
          ? t("settings.plugin.langNode.nodeMissing")
          : null,
  );

  // Header state derivation (proposal C.3): toggle, applicability, presence.
  const headerState = $derived.by(() => {
    if (nodeMissing) return { text: t("settings.bridge.stateNodeMissing"), tone: "warn" as const };
    if (!enabled) return { text: t("settings.pluginTech.disabled"), tone: "off" as const };
    if (windowsOnly) return { text: t("settings.plugin.runtime.windowsOnly"), tone: "off" as const };
    if (!runtime) {
      // Legacy AHK payloads ship an English `label` ("available · v1, v2",
      // "not installed", ...). Map the state instead of printing it verbatim.
      if (isAhk && ahkStatus) {
        const mapped =
          ahkStatus.state === "available"
            ? t("settings.pluginTech.available")
            : ahkStatus.state === "disabled"
              ? t("settings.pluginTech.disabled")
              : ahkStatus.state === "missing"
                ? t("settings.plugin.runtime.notDetected")
                : ahkStatus.state === "windows-only"
                  ? t("settings.plugin.runtime.windowsOnly")
                  : null;
        if (mapped) {
          return { text: mapped, tone: ahkStatus.available ? ("ok" as const) : ("off" as const) };
        }
      }
      if (entry) {
        return entry.available
          ? { text: t("settings.pluginTech.available"), tone: "ok" as const }
          : { text: t("settings.pluginTech.disabled"), tone: "off" as const };
      }
      return { text: t("settings.pluginTech.available"), tone: "ok" as const };
    }
    if (!runtime.found) return { text: t("settings.plugin.runtime.notDetected"), tone: "warn" as const };
    if (runtime.detail === "daemon-unreachable") {
      return { text: t("settings.plugin.runtime.daemonUnreachable"), tone: "warn" as const };
    }
    return { text: t("settings.pluginTech.available"), tone: "ok" as const };
  });

  // Runtime row (proposal C.3). Null means unknown: runtime absent (older
  // server / cold cache) is never rendered as "not detected".
  const runtimeText = $derived.by((): string | null => {
    if (runtime) {
      if (runtime.detail === "windows-only") return t("settings.plugin.runtime.windowsOnly");
      const tool = runtime.tool || t(headingKey);
      if (!runtime.found) return `${tool} · ${t("settings.plugin.runtime.notDetected")}`;
      return runtime.version
        ? `${tool} · ${runtime.version}`
        : `${tool} · ${t("settings.plugin.runtime.installed")}`;
    }
    if (isNode && bridge?.status?.nodeVersion) return `node · ${bridge.status.nodeVersion}`;
    if (isAhk) {
      if (legacyWindowsOnly) return t("settings.plugin.runtime.windowsOnly");
      const interpreters = ahkStatus?.interpreters ?? [];
      const installed = interpreters
        .filter((item) => item.installed === true || (item.installed == null && Boolean(item.path)))
        .map((item) => item.version);
      if (installed.length) return `AutoHotkey · ${installed.join(", ")}`;
      if (interpreters.length) return `AutoHotkey · ${t("settings.plugin.runtime.notDetected")}`;
    }
    return null;
  });

  const detailPath = $derived(
    isNode || isDocker || isSwift
      ? (runtime?.path ?? (isNode ? bridge?.status?.nodePath : null) ?? null)
      : null,
  );
  const runtimeTitle = $derived.by(() => {
    const base = runtimeText ?? `— · ${t("settings.bridgeUnknown")}`;
    return detailPath && !base.includes(detailPath) ? `${base} · ${detailPath}` : base;
  });

  const bridgeReason = $derived.by(() => {
    const status = bridge?.status;
    if (!status) return null;
    if (status.state === "node-missing") return t("settings.plugin.langNode.nodeMissing");
    if (status.state === "plugin-missing") return t("settings.pluginMissing");
    return status.error ?? null;
  });

  // The payload ships an English label ("disabled", "available · Node 22", …).
  // The dialog is localised, so the value is derived from the state instead.
  const bridgeValue = $derived.by(() => {
    const status = bridge?.status;
    if (!status) return t("settings.bridgeUnknown");
    switch (status.state) {
      case "available":
        return t("settings.pluginTech.available");
      case "disabled":
        return t("settings.pluginTech.disabled");
      case "node-missing":
        return t("settings.plugin.langNode.nodeMissing");
      case "plugin-missing":
        return t("settings.pluginMissing");
      case "opt-in-required":
        return t("settings.plugin.detail.bridgeOptIn");
      case "error":
        return t("settings.plugin.detail.stateError");
      default:
        return t("settings.bridgeUnknown");
    }
  });

  const hasBridgeDetails = $derived(isNode && Boolean(bridgeReason || detailPath));
  const ahkInterpreters = $derived(
    ahkStatus?.interpreters?.length
      ? ahkStatus.interpreters
      : [
          { version: "v1", installed: false },
          { version: "v2", installed: false },
        ],
  );
  const dockerDaemon = $derived(isDocker && runtime?.detail === "daemon-unreachable");
  const hasDetails = $derived(
    hasBridgeDetails ||
      isAhk ||
      isDocker ||
      isNode ||
      Boolean(detailPath && (isDocker || isSwift)) ||
      runtime != null,
  );

  // Labelled rows for the dialog: everything the card knows, one value per
  // row. Values that are not known are omitted rather than guessed.
  type DetailRow = {
    label: string;
    value: string;
    mono?: boolean;
    title?: string | null;
    warn?: boolean;
  };

  const runtimeName = $derived.by(() => {
    if (runtime?.tool) return runtime.tool;
    if (isNode) return "node";
    if (isAhk) return "AutoHotkey";
    return t(headingKey);
  });

  const versionText = $derived.by(() => {
    if (runtime) {
      if (windowsOnly) return t("settings.plugin.runtime.notApplicable");
      if (runtime.version) return runtime.version;
      return runtime.found
        ? t("settings.plugin.runtime.installed")
        : t("settings.plugin.runtime.notDetected");
    }
    if (isNode && bridge?.status?.nodeVersion) return bridge.status.nodeVersion;
    if (isAhk) {
      const installed = ahkInterpreters
        .filter((item) => item.installed === true || (item.installed == null && Boolean(item.path)))
        .map((item) => item.version);
      return installed.length ? installed.join(", ") : t("settings.plugin.runtime.notDetected");
    }
    return t("settings.bridgeUnknown");
  });

  const detailRows = $derived.by((): DetailRow[] => {
    const rows: DetailRow[] = [
      { label: t("settings.plugin.detail.status"), value: headerState.text },
      { label: t("settings.plugin.detail.runtime"), value: runtimeName },
      { label: t("settings.plugin.detail.version"), value: versionText },
    ];
    if (detailPath) {
      rows.push({
        label: t("settings.plugin.detail.path"),
        value: detailPath,
        mono: true,
        title: detailPath,
      });
    }
    if (isNode) {
      const status = bridge?.status;
      rows.push({
        label: t("settings.plugin.detail.bridge"),
        value: bridgeValue,
        // The server error text is free-form English: keep it as a tooltip
        // rather than printing it as the row value.
        title: status?.state === "error" ? (status.error ?? null) : null,
        warn: Boolean(bridgeReason),
      });
      rows.push({
        label: t("settings.plugin.detail.coverage"),
        value: t("settings.plugin.langNode.covers"),
      });
    }
    if (isDocker && runtime) {
      rows.push({
        label: t("settings.plugin.detail.daemon"),
        value: dockerDaemon
          ? t("settings.plugin.runtime.daemonUnreachable")
          : t("settings.plugin.detail.daemonReachable"),
        warn: dockerDaemon,
      });
    }
    if (isAhk && ahkStatus?.reason) {
      rows.push({
        label: t("settings.plugin.detail.note"),
        value: ahkStatus.reason,
        warn: true,
      });
    }
    return rows;
  });

  async function toggleDetails() {
    expanded = !expanded;
    if (expanded) {
      await tick();
      layerEl?.focus();
    }
  }

  function closeDetails() {
    if (!expanded) return;
    expanded = false;
    triggerEl?.focus();
  }

  // The dialog is the only tabbable region while open: Tab and Shift+Tab cycle
  // inside it, Escape closes it and returns focus to the trigger.
  function focusables(): HTMLElement[] {
    if (!layerEl) return [];
    return Array.from(
      layerEl.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
      ),
    ).filter((el) => el.offsetParent !== null || el === document.activeElement);
  }

  function onKeydown(event: KeyboardEvent) {
    if (!expanded) return;
    if (event.key === "Escape") {
      event.stopPropagation();
      event.preventDefault();
      closeDetails();
      return;
    }
    if (event.key !== "Tab") return;
    const items = focusables();
    if (!items.length) {
      event.preventDefault();
      layerEl?.focus();
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement as HTMLElement | null;
    if (event.shiftKey) {
      if (active === first || active === layerEl || !layerEl?.contains(active)) {
        event.preventDefault();
        last.focus();
      }
    } else if (active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  // Backdrop clicks close; clicks inside the dialog never reach this handler.
  function onLayerPointer(event: MouseEvent) {
    if (event.target === event.currentTarget) closeDetails();
  }

  // A stale click (dispatched before the lock disabled the input) must never
  // queue a config write: the handler re-checks the lock and the reason, then
  // restores the input to its saved value.
  function handleToggle(event: Event & { currentTarget: HTMLInputElement }) {
    const input = event.currentTarget;
    const next = input.checked;
    if (scanLocked || saving || Boolean(disabledReason)) {
      input.checked = enabled;
      return;
    }
    onToggle(next);
  }
</script>

<section
  class="settings-card plugin-card"
  data-plugin={uiId}
  data-scan-locked={scanLocked ? "true" : "false"}
>
  <header class="plugin-head">
    <span class="plugin-icon" aria-hidden="true">
      {#if brandSvg}
        <span class="plugin-brand">{@html brandSvg}</span>
      {:else}
        <span class="plugin-monogram">{monogram}</span>
      {/if}
    </span>
    <div class="plugin-title">
      <h3 class="settings-heading plugin-name">{t(headingKey)}</h3>
      <span
        class="plugin-status"
        data-plugin-state
        class:ok={headerState.tone === "ok"}
        class:warn={headerState.tone === "warn"}
        class:off={headerState.tone === "off"}
      >
        {headerState.text}
      </span>
    </div>
    {#if officialUrl}
      <a
        class="plugin-official"
        data-official-link
        href={officialUrl}
        target="_blank"
        rel="noopener noreferrer"
        aria-label={t("settings.plugin.officialSite", { name: t(headingKey) })}
      >
        <Icon name="external" size={12} />
      </a>
    {/if}
  </header>

  <div class="plugin-body">
    <p class="plugin-purpose">{t(purposeKey)}</p>
    <p class="plugin-runtime" data-runtime class:dim={!enabled} title={runtimeTitle}>
      {#if runtimeText}{runtimeText}{:else}— · {t("settings.bridgeUnknown")}{/if}
    </p>
    {#if isNode}
      <p class="plugin-cover" data-node-cover>{t("settings.plugin.langNode.covers")}</p>
    {/if}
  </div>

  {#if hasDetails}
    <button
      class="plugin-details-btn"
      type="button"
      data-details-toggle
      aria-haspopup="dialog"
      aria-expanded={expanded}
      tabindex={expanded ? -1 : 0}
      bind:this={triggerEl}
      onclick={toggleDetails}
    >
      <span class="chevron" class:open={expanded} aria-hidden="true"></span>
      {t("settings.plugin.details")}
    </button>
  {/if}

  <div class="plugin-foot">
    <label
      class="plugin-toggle"
      class:blocked={disabledReason}
      title={disabledReason ?? undefined}
    >
      <input
        type="checkbox"
        checked={enabled}
        disabled={saving || Boolean(disabledReason)}
        data-plugin-switch
        onchange={handleToggle}
      />
      {t(enableKey)}
    </label>
    <p class="plugin-reason" data-plugin-reason title={disabledReason ?? undefined}>
      {disabledReason ?? ""}
    </p>
  </div>

  {#if hasDetails && expanded}
    <!-- A real modal: fixed to the viewport, so the card grid never moves. -->
    <div class="plugin-modal-layer" data-details-modal role="presentation" onclick={onLayerPointer}>
      <div
        class="plugin-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby={modalTitleId}
        tabindex="-1"
        bind:this={layerEl}
        onkeydown={onKeydown}
      >
        <header class="plugin-modal-head">
          <div class="plugin-modal-title">
            <span class="plugin-modal-kicker">{t("settings.plugin.details")}</span>
            <h2 id={modalTitleId} class="plugin-modal-name">{t(headingKey)}</h2>
          </div>
          <button
            class="plugin-modal-close"
            type="button"
            data-details-close
            aria-label={t("settings.plugin.detailsClose")}
            onclick={closeDetails}
          >
            <Icon name="close" size={14} />
          </button>
        </header>
        <div class="plugin-modal-body" data-details-body>
          <dl class="plugin-modal-rows">
            {#each detailRows as row (row.label)}
              <div class="plugin-modal-row" class:warn={row.warn}>
                <dt>{row.label}</dt>
                <dd class:mono={row.mono} title={row.title ?? undefined}>{row.value}</dd>
              </div>
            {/each}
            {#if isAhk}
              <div class="plugin-modal-row">
                <dt>{t("settings.plugin.detail.interpreters")}</dt>
                <dd>
                  <ul class="plugin-modal-list">
                    {#each ahkInterpreters as item (item.version)}
                      {@const installed =
                        item.installed === true || (item.installed == null && Boolean(item.path))}
                      <li class:missing={!installed}>
                        <span class="plugin-modal-item-name">AutoHotkey {item.version}</span>
                        <span class="plugin-modal-item-state">
                          {installed
                            ? t("settings.plugin.ahk.installed")
                            : t("settings.plugin.ahk.notInstalled")}
                        </span>
                        {#if installed && item.path}
                          <code title={item.path}>{item.path}</code>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                </dd>
              </div>
            {/if}
          </dl>
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .plugin-card {
    display: flex;
    flex-direction: column;
    height: 100%;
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
    width: 1.75rem;
    height: 1.75rem;
    border-radius: var(--radius-lg);
    border: 1px solid var(--line);
    background: rgba(255, 255, 255, 0.03);
    color: var(--muted);
    flex: none;
    transition: color 160ms ease;
  }
  .plugin-card:hover .plugin-icon,
  .plugin-card:focus-within .plugin-icon {
    color: var(--text);
  }
  .plugin-brand {
    display: inline-flex;
  }
  .plugin-brand :global(svg) {
    width: 18px;
    height: 18px;
    display: block;
    fill: currentColor;
  }
  .plugin-monogram {
    font-size: var(--font-size-xs);
    font-weight: 650;
    letter-spacing: 0.02em;
  }
  .plugin-title {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1;
  }
  .plugin-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .plugin-status {
    font-size: var(--font-size-xs);
    color: var(--muted);
    font-weight: 550;
  }
  .plugin-status.ok { color: var(--success-text); }
  .plugin-status.warn { color: var(--warn-text); }
  .plugin-status.off { color: var(--muted); }
  .plugin-official {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--control-h);
    height: var(--control-h);
    margin-left: auto;
    flex: none;
    color: var(--muted);
    border-radius: var(--radius);
    text-decoration: none;
  }
  .plugin-official:hover,
  .plugin-official:focus-visible {
    color: var(--accent);
  }
  /* Details open in a real modal fixed to the viewport: the card it was opened
     from keeps its exact height, and its switch keeps its offset. */
  .plugin-modal-layer {
    position: fixed;
    inset: 0;
    z-index: 74;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
    background: var(--overlay-scrim);
    backdrop-filter: blur(2px);
    animation: plugin-scrim-in 160ms ease-out;
  }
  .plugin-modal {
    display: flex;
    flex-direction: column;
    width: min(640px, 100%);
    max-height: 100%;
    min-height: 0;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-lg);
    background: var(--surface-popover);
    box-shadow: var(--shadow);
    color: var(--text);
    animation: plugin-modal-in 180ms ease-out;
  }
  .plugin-modal:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .plugin-modal-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 12px 12px 10px 16px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .plugin-modal-title {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .plugin-modal-kicker {
    font-size: var(--font-size-xs);
    font-weight: 650;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .plugin-modal-name {
    margin: 0;
    font-size: var(--font-size);
    font-weight: 650;
    letter-spacing: -0.01em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .plugin-modal-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--control-h);
    height: var(--control-h);
    padding: 0;
    border: 0;
    border-radius: var(--radius-xs);
    background: transparent;
    color: var(--muted);
    cursor: pointer;
    flex: none;
  }
  .plugin-modal-close:hover,
  .plugin-modal-close:focus-visible {
    color: var(--text);
    background: rgba(255, 255, 255, 0.06);
  }
  /* The body is the only scroller, and only when the content is genuinely
     taller than the viewport allows. */
  .plugin-modal-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 12px 16px 16px;
    scrollbar-width: thin;
    scrollbar-color: var(--line-strong) transparent;
  }
  .plugin-modal-rows {
    display: grid;
    grid-template-columns: minmax(88px, 116px) minmax(0, 1fr);
    gap: 8px 16px;
    margin: 0;
  }
  .plugin-modal-row {
    display: contents;
  }
  .plugin-modal-rows dt {
    font-size: var(--font-size-xs);
    font-weight: 650;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
    line-height: 1.5;
    padding-top: 1px;
  }
  .plugin-modal-rows dd {
    margin: 0;
    min-width: 0;
    font-size: var(--font-size-sm);
    line-height: 1.5;
    color: var(--text);
    overflow-wrap: anywhere;
  }
  .plugin-modal-row.warn dd {
    color: var(--warn-text);
  }
  .plugin-modal-rows dd.mono {
    font-family: var(--mono);
    font-size: var(--font-size-xs);
    color: var(--text);
  }
  .plugin-modal-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
  }
  .plugin-modal-list li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 1px 8px;
    font-size: var(--font-size-sm);
    line-height: 1.45;
  }
  .plugin-modal-item-name {
    font-weight: 600;
    color: var(--text);
  }
  .plugin-modal-list li.missing .plugin-modal-item-name {
    color: var(--muted);
  }
  .plugin-modal-item-state {
    color: var(--muted);
    font-size: var(--font-size-sm);
    white-space: nowrap;
  }
  .plugin-modal-list code {
    grid-column: 1 / -1;
    font-family: var(--mono);
    font-size: var(--font-size-xs);
    color: var(--muted);
    overflow-wrap: anywhere;
    min-width: 0;
  }
  @keyframes plugin-scrim-in {
    from { opacity: 0; }
    to { opacity: 1; }
  }
  @keyframes plugin-modal-in {
    from { opacity: 0; transform: translateY(4px) scale(0.995); }
    to { opacity: 1; transform: none; }
  }
  @media (max-width: 760px) {
    .plugin-modal-layer { padding: 8px; }
    .plugin-modal { width: 100%; max-height: 100%; }
    .plugin-modal-rows { grid-template-columns: minmax(0, 1fr); gap: 2px 0; }
    .plugin-modal-rows dt { padding-top: 6px; }
  }
  .plugin-body {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    min-height: 0;
  }
  .plugin-purpose {
    margin: 0 0 0.45rem;
    font-size: var(--font-size-sm);
    color: var(--muted);
    line-height: 1.45;
    min-height: calc(var(--font-size-sm) * 1.45 * 2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .plugin-runtime {
    margin: 0;
    font-size: var(--font-size-sm);
    color: var(--muted);
    line-height: 1.45;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
    max-width: 100%;
  }
  .plugin-runtime.dim { opacity: 0.55; }
  .plugin-cover {
    margin: 0.35rem 0 0;
    font-size: var(--font-size-xs);
    color: var(--muted);
    line-height: 1.4;
  }
  .plugin-details-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: var(--control-h);
    margin-top: 0.35rem;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--muted);
    font-size: var(--font-size-xs);
    font-weight: 600;
    cursor: pointer;
    align-self: flex-start;
    flex: none;
  }
  .plugin-details-btn:hover { color: var(--text); }
  .plugin-details-btn:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  /* Uniform foot: the switch always sits in the same place, with one reserved
     line under it for the short disabled reason (empty when the switch works). */
  .plugin-foot {
    flex: none;
    margin-top: 0.5rem;
  }
  .plugin-toggle {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    min-height: var(--control-h);
    font-size: var(--font-size-xs);
  }
  .plugin-toggle input {
    accent-color: var(--accent);
    flex: none;
  }
  .plugin-toggle.blocked {
    color: var(--muted);
  }
  .plugin-toggle input:disabled {
    opacity: 0.5;
  }
  .plugin-reason {
    margin: 2px 0 0;
    min-height: calc(var(--font-size-xs) * 1.4);
    font-size: var(--font-size-xs);
    line-height: 1.4;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  @media (prefers-reduced-motion: reduce) {
    .plugin-icon,
    .plugin-modal-layer,
    .plugin-modal {
      transition: none;
      animation: none;
    }
  }
</style>
