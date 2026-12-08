<script lang="ts">
  import { setConfigBridge } from "$lib/dashboard.svelte";
  import { t } from "$lib/i18n.svelte";
  import type { BridgeStatus, ConfigBridgeMode } from "$lib/types";
  import Icon from "../Icon.svelte";

  let {
    status,
    configBridge,
    saving,
  }: {
    status?: BridgeStatus | null;
    configBridge?: ConfigBridgeMode;
    saving: boolean;
  } = $props();
</script>

<section class="settings-card plugin-card" data-plugin="nodejs">
  <header class="plugin-head">
    <span class="plugin-icon" aria-hidden="true"><Icon name="code" size={16} /></span>
    <div class="plugin-title">
      <h2 class="settings-heading">{t("settings.plugin.node")}</h2>
      <span
        class="plugin-status"
        class:ok={status?.available}
        class:off={(configBridge ?? "on") === "off" || status?.state === "disabled"}
      >
        {status?.label
          ?? ((configBridge ?? "on") === "off" ? t("settings.bridgeOff") : t("settings.bridgeUnknown"))}
      </span>
    </div>
  </header>
  {#if status?.state === "node-missing"}
    <p class="plugin-reason">{t("settings.nodeMissing")}</p>
  {:else if status?.state === "plugin-missing"}
    <p class="plugin-reason">{t("settings.pluginMissing")}</p>
  {:else if status?.error}
    <p class="plugin-reason">{status.error}</p>
  {:else if status?.nodeVersion}
    <p class="plugin-reason muted">Node {status.nodeVersion}{status.nodePath ? ` · ${status.nodePath}` : ""}</p>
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
      checked={(configBridge ?? "on") !== "off"}
      disabled={saving}
      onchange={(event) =>
        setConfigBridge((event.currentTarget.checked ? "on" : "off") as ConfigBridgeMode)}
    />
    {t("settings.plugin.node.enable")}
  </label>
</section>

<style>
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
    border-radius: var(--radius-lg);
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
    font-size: var(--font-size-xs);
    color: var(--muted);
    font-weight: 550;
  }
  .plugin-status.ok { color: var(--success-text); }
  .plugin-status.off { color: var(--muted); }
  .plugin-reason {
    margin: 0 0 0.55rem;
    font-size: var(--font-size-sm);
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
    font-size: var(--font-size-sm);
    color: var(--muted);
    line-height: 1.45;
  }
  .plugin-reads code {
    font-family: var(--mono);
    font-size: var(--font-size-xs);
    color: var(--text);
  }
  .check-row {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    margin: 0.65rem 0 0.85rem;
    font-size: var(--font-size-xs);
  }
  .autostart-row { margin: 0 0 0.45rem; }
</style>
