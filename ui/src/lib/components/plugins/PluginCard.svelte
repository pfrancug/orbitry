<script lang="ts">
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
    bridgeStatus = null,
    ahkStatus = null,
    enabled,
    saving,
    toggleDisabled = false,
    toggleTitle = undefined,
    onToggle,
  }: {
    uiId: string;
    headingKey: string;
    purposeKey: string;
    enableKey: string;
    officialUrl?: string | null;
    entry?: PluginStatus | null;
    bridgeStatus?: BridgeStatus | null;
    ahkStatus?: AhkStatus | null;
    enabled: boolean;
    saving: boolean;
    toggleDisabled?: boolean;
    toggleTitle?: string;
    onToggle: (enabled: boolean) => void;
  } = $props();

  const isBridge = $derived(uiId === "nodejs");
  const isAhk = $derived(uiId === "ahk");
  const isDocker = $derived(uiId === "docker");
  const isSwift = $derived(uiId === "swift");
  const brandSvg = $derived(brandSvgs[uiId] ?? null);
  const monogram = $derived(monograms[uiId] ?? "");

  let expanded = $state(false);
  const detailsId = $derived(`${uiId}-details`);

  const runtime = $derived(entry?.runtime ?? null);
  const legacyWindowsOnly = $derived(
    isAhk && (ahkStatus?.windows === false || ahkStatus?.state === "windows-only"),
  );
  const windowsOnly = $derived(
    runtime?.detail === "windows-only" || legacyWindowsOnly || entry?.state === "windows-only",
  );

  // Header state derivation (proposal C.3): toggle, applicability, presence.
  const headerState = $derived.by(() => {
    if (!enabled) return { text: t("settings.pluginTech.disabled"), tone: "off" as const };
    if (windowsOnly) return { text: t("settings.plugin.runtime.windowsOnly"), tone: "off" as const };
    if (!runtime) {
      const legacyLabel = isBridge
        ? bridgeStatus?.label
        : isAhk
          ? ahkStatus?.label
          : null;
      if (legacyLabel) {
        const available = isBridge ? bridgeStatus?.available : ahkStatus?.available;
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
    if (isBridge && bridgeStatus?.nodeVersion) return `node · ${bridgeStatus.nodeVersion}`;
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
    isBridge || isDocker || isSwift
      ? (runtime?.path ?? (isBridge ? bridgeStatus?.nodePath : null) ?? null)
      : null,
  );
  const runtimeTitle = $derived.by(() => {
    const base = runtimeText ?? `— · ${t("settings.bridgeUnknown")}`;
    return detailPath && !base.includes(detailPath) ? `${base} · ${detailPath}` : base;
  });

  const bridgeReason = $derived.by(() => {
    if (!isBridge || !bridgeStatus) return null;
    if (bridgeStatus.state === "node-missing") return t("settings.nodeMissing");
    if (bridgeStatus.state === "plugin-missing") return t("settings.pluginMissing");
    return bridgeStatus.error ?? null;
  });
  const hasBridgeDetails = $derived(isBridge && Boolean(bridgeReason || detailPath));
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
</script>

<section class="settings-card plugin-card" data-plugin={uiId}>
  <header class="plugin-head">
    <span class="plugin-icon" aria-hidden="true">
      {#if isBridge}
        <Icon name="bridge" size={18} />
      {:else if brandSvg}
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

  <p class="plugin-purpose">{t(purposeKey)}</p>
  <p class="plugin-runtime" data-runtime class:dim={!enabled} title={runtimeTitle}>
    {#if runtimeText}{runtimeText}{:else}— · {t("settings.bridgeUnknown")}{/if}
  </p>

  {#if hasDetails}
    <button
      class="plugin-details-btn"
      type="button"
      data-details-toggle
      aria-expanded={expanded}
      aria-controls={detailsId}
      onclick={() => (expanded = !expanded)}
    >
      <span class="chevron" class:open={expanded} aria-hidden="true"></span>
      {t("settings.plugin.details")}
    </button>
    <div id={detailsId} class="reveal" class:open={expanded}>
      <div class="reveal-inner plugin-details-inner">
        {#if isBridge && bridgeReason}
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
        {#if detailPath && (isBridge || isDocker || isSwift)}
          <p class="plugin-detail-line">
            <code title={detailPath}>{detailPath}</code>
          </p>
        {/if}
      </div>
    </div>
  {/if}

  <label class="check-row autostart-row plugin-toggle" title={toggleTitle}>
    <input
      type="checkbox"
      checked={enabled}
      disabled={saving || toggleDisabled}
      onchange={(event) => onToggle(event.currentTarget.checked)}
    />
    {t(enableKey)}
  </label>
</section>

<style>
  .plugin-card {
    display: flex;
    flex-direction: column;
    height: 100%;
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
  }
  .plugin-runtime.dim { opacity: 0.55; }
  .plugin-details-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: var(--control-h);
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--muted);
    font-size: var(--font-size-xs);
    font-weight: 600;
    cursor: pointer;
    align-self: flex-start;
  }
  .plugin-details-btn:hover { color: var(--text); }
  .plugin-details-inner {
    display: grid;
    gap: 0.35rem;
    padding-bottom: 0.35rem;
  }
  .plugin-detail-line {
    margin: 0;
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
  }
  .plugin-versions {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 0.35rem;
  }
  .plugin-versions li {
    display: grid;
    gap: 1px;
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
  .plugin-toggle {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    margin-top: auto;
    padding-top: 0.65rem;
    font-size: var(--font-size-xs);
  }
  .plugin-toggle input {
    accent-color: var(--accent);
    flex: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .plugin-icon { transition: none; }
  }
</style>
