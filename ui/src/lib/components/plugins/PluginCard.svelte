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
  const detailsId = $derived(`${uiId}-details`);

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

  // One disabled treatment for every card: a short reason on the foot rail.
  // Only a platform mismatch or a mandatory missing runtime blocks the switch;
  // an optional tool that is merely absent is reported in the runtime line, so
  // the plugin can still be enabled ahead of the install.
  const disabledReason = $derived(
    windowsOnly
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
      const legacyLabel = isAhk ? ahkStatus?.label : null;
      if (legacyLabel) {
        const available = ahkStatus?.available;
        return { text: legacyLabel, tone: available ? ("ok" as const) : ("off" as const) };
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
    hasBridgeDetails || isAhk || dockerDaemon || Boolean(detailPath && (isDocker || isSwift)),
  );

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

  function onKeydown(event: KeyboardEvent) {
    if (event.key === "Escape" && expanded) {
      event.stopPropagation();
      closeDetails();
    }
  }
</script>

<section class="settings-card plugin-card" data-plugin={uiId} onkeydown={onKeydown}>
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

    {#if hasDetails}
      <div
        id={detailsId}
        class="plugin-details-layer"
        class:open={expanded}
        data-details-layer
        role="dialog"
        aria-modal="false"
        aria-label={t("settings.plugin.details")}
        aria-hidden={!expanded}
        inert={!expanded}
        tabindex="-1"
        bind:this={layerEl}
      >
        <div class="plugin-details-head">
          <span class="plugin-details-title">{t("settings.plugin.details")}</span>
          <button
            class="plugin-details-close"
            type="button"
            data-details-close
            aria-label={t("settings.plugin.detailsClose")}
            onclick={closeDetails}
          >
            <Icon name="close" size={12} />
          </button>
        </div>
        <div class="plugin-details-scroll">
          <div class="reveal-inner plugin-details-inner">
            {#if bridgeReason}
              <p class="plugin-detail-line">{bridgeReason}</p>
            {/if}
            {#if isAhk}
              {#if ahkStatus?.reason}
                <p class="plugin-detail-line">{ahkStatus.reason}</p>
              {/if}
              <ul class="plugin-versions">
                {#each ahkInterpreters as item (item.version)}
                  {@const installed =
                    item.installed === true || (item.installed == null && Boolean(item.path))}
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
            {/if}
            {#if dockerDaemon}
              <p class="plugin-detail-line">{t("settings.plugin.runtime.daemonUnreachable")}</p>
            {/if}
            {#if detailPath && (isNode || isDocker || isSwift)}
              <p class="plugin-detail-line">
                <code title={detailPath}>{detailPath}</code>
              </p>
            {/if}
          </div>
        </div>
      </div>
    {/if}
  </div>

  {#if hasDetails}
    <button
      class="plugin-details-btn"
      type="button"
      data-details-toggle
      aria-expanded={expanded}
      aria-controls={detailsId}
      aria-haspopup="dialog"
      tabindex={expanded ? -1 : 0}
      bind:this={triggerEl}
      onclick={toggleDetails}
    >
      <span class="chevron" class:open={expanded} aria-hidden="true"></span>
      {t("settings.plugin.details")}
    </button>
  {/if}

  <div class="plugin-foot">
    <label class="plugin-toggle" class:blocked={disabledReason} title={disabledReason ?? undefined}>
      <input
        type="checkbox"
        checked={enabled}
        disabled={saving || Boolean(disabledReason)}
        onchange={(event) => onToggle(event.currentTarget.checked)}
      />
      {t(enableKey)}
    </label>
    <p class="plugin-reason" data-plugin-reason title={disabledReason ?? undefined}>
      {disabledReason ?? ""}
    </p>
  </div>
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
  /* The middle band carries the descriptive lines; it is also the anchor box
     for the details layer, so the layer can cover it without moving anything. */
  .plugin-body {
    position: relative;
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
  /* Details live in their own layer over the middle band: absolute, so the
     grid row height never changes. The layer scrolls on its own when the
     content is taller than the band the card already reserves. */
  .plugin-details-layer {
    position: absolute;
    inset: 0;
    z-index: 3;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius);
    background: var(--surface-popover);
    box-shadow: var(--shadow);
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transition: opacity 160ms ease;
  }
  .plugin-details-layer.open {
    opacity: 1;
    visibility: visible;
    pointer-events: auto;
  }
  .plugin-details-layer:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .plugin-details-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 0 2px 0 8px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .plugin-details-title {
    font-size: var(--font-size-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--text);
  }
  .plugin-details-close {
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
  .plugin-details-close:hover,
  .plugin-details-close:focus-visible {
    color: var(--text);
    background: rgba(255, 255, 255, 0.06);
  }
  .plugin-details-scroll {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 0.35rem 8px 0.25rem;
    scrollbar-width: thin;
    scrollbar-color: var(--line-strong) transparent;
  }
  .plugin-details-inner {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.35rem;
  }
  /* The inner block reuses the .reveal-inner hook (visibility/clipping rules
     from projects.css apply while closed); when the layer is open the content
     is visible and the scroll container above owns the clipping. */
  .plugin-details-layer .plugin-details-inner {
    overflow: visible;
    transition: none;
  }
  .plugin-details-layer.open .plugin-details-inner {
    visibility: visible;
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
  .plugin-detail-line {
    margin: 0;
    min-width: 0;
    font-size: var(--font-size-sm);
    color: var(--muted);
    line-height: 1.45;
    overflow-wrap: anywhere;
  }
  .plugin-detail-line code,
  .plugin-versions code {
    font-family: var(--mono);
    font-size: var(--font-size-xs);
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    display: block;
    min-width: 0;
    max-width: 100%;
  }
  .plugin-versions {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.35rem;
  }
  .plugin-versions li {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1px;
    min-width: 0;
    font-size: var(--font-size-sm);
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
    .plugin-details-layer { transition: none; }
  }
</style>
