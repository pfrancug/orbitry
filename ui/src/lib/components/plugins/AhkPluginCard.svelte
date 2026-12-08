<script lang="ts">
  import { setAhkPlugin } from "$lib/dashboard.svelte";
  import { t } from "$lib/i18n.svelte";
  import type { AhkStatus } from "$lib/types";
  import Icon from "../Icon.svelte";

  let {
    status,
    ahkPlugin,
    saving,
  }: {
    status?: AhkStatus | null;
    ahkPlugin?: boolean;
    saving: boolean;
  } = $props();
</script>

<section class="settings-card plugin-card" data-plugin="ahk">
  <header class="plugin-head">
    <span class="plugin-icon" aria-hidden="true"><Icon name="terminal" size={16} /></span>
    <div class="plugin-title">
      <h2 class="settings-heading">{t("settings.plugin.ahk")}</h2>
      <span
        class="plugin-status"
        class:ok={status?.available}
        class:off={!status?.available}
      >
        {status?.label ?? t("settings.bridgeUnknown")}
      </span>
    </div>
  </header>
  {#if status?.reason}
    <p class="plugin-reason">{status.reason}</p>
  {/if}
  <ul class="plugin-versions">
    {#each (status?.interpreters?.length
      ? status.interpreters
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
  <label class="check-row autostart-row" title={status?.windows === false ? (status?.reason ?? undefined) : undefined}>
    <input
      type="checkbox"
      checked={ahkPlugin !== false}
      disabled={saving || status?.windows === false}
      onchange={(event) => setAhkPlugin(event.currentTarget.checked)}
    />
    {t("settings.plugin.ahk.enable")}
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
  .plugin-versions code {
    font-family: var(--mono);
    font-size: var(--font-size-xs);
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
    font-size: var(--font-size-xs);
  }
  .autostart-row { margin: 0 0 0.45rem; }
</style>
