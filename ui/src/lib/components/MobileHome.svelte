<script lang="ts">
  import { dash, startBlockReason } from "$lib/dashboard.svelte";
  import {
    displayRunPorts,
    findPart,
    groupNameFor,
    partTitle,
  } from "$lib/format";
  import { i18n, t } from "$lib/i18n.svelte";
  import { loadRecent, MAX_RECENT, type RecentScript } from "$lib/recent";
  import { isPending, runState, startScript, stopScript } from "$lib/runs.svelte";
  import PortChips from "./PortChips.svelte";

  let now = $state(Date.now());
  let recent = $state<RecentScript[]>(loadRecent());
  const locale = $derived(i18n.locale);

  $effect(() => {
    const timer = setInterval(() => {
      now = Date.now();
      recent = loadRecent();
    }, 1000);
    return () => clearInterval(timer);
  });

  const running = $derived(runState.runs.filter((run) => run.status === "running"));
  const recentAvailable = $derived(
    recent.filter((item) => findPart(item.partId, dash.groups)).slice(0, MAX_RECENT),
  );

  function runLabel(partId: string, partName: string): string {
    const part = findPart(partId, dash.groups);
    if (!part) return partName;
    const group = groupNameFor(partId, dash.groups);
    const title = partTitle(part);
    return group && group !== title ? `${group} / ${title}` : title;
  }
</script>

<div class="mobile-home" data-locale={locale}>
  <header class="mobile-head">
    <h1>Orbitry</h1>
    <p>{t("mobile.subtitle")}</p>
  </header>

  <section class="mobile-section">
    <h2>{t("overview.running")}</h2>
    {#if running.length === 0}
      <p class="mobile-empty">{t("mobile.noneRunning")}</p>
    {:else}
      <ul class="mobile-list">
        {#each running as run (run.id)}
          {@const part = findPart(run.partId, dash.groups) ?? null}
          {@const ports = displayRunPorts(run, part)}
          <li class="mobile-card">
            <div class="mobile-card-main">
              <strong>{runLabel(run.partId, run.partName)}</strong>
              <span class="badge quiet">{run.script}</span>
              <div class="mobile-ports">
                <PortChips {ports} health={run.health} {part} script={run.script} />
              </div>
            </div>
            <button
              class="btn danger"
              type="button"
              disabled={isPending(run.partId, run.script)}
              onclick={() => stopScript(run.partId, run.script)}
            >
              {t("overview.stop")}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <section class="mobile-section">
    <h2>{t("overview.recentlyUsed")}</h2>
    {#if recentAvailable.length === 0}
      <p class="mobile-empty">{t("mobile.noneRecent")}</p>
    {:else}
      <ul class="mobile-list">
        {#each recentAvailable as item (`${item.partId}::${item.script}::${item.at}`)}
          <li class="mobile-card">
            <div class="mobile-card-main">
              <strong>{runLabel(item.partId, item.partName)}</strong>
              <span class="badge quiet">{item.script}</span>
            </div>
            <span title={startBlockReason(item.partId, item.script) ?? t("script.start")}>
              <button
                class="btn primary"
                type="button"
                disabled={isPending(item.partId, item.script) || Boolean(startBlockReason(item.partId, item.script))}
                title={startBlockReason(item.partId, item.script) ?? t("script.start")}
                onclick={() => startScript(item.partId, item.script, dash.groups)}
              >
                {t("script.start")}
              </button>
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
  <span class="sr-only">{now}</span>
</div>

<style>
  .mobile-home {
    display: grid;
    gap: 1.1rem;
    padding: 0.85rem 0.85rem 1.5rem;
  }
  .mobile-head h1 {
    margin: 0;
    font-size: 1.15rem;
  }
  .mobile-head p {
    margin: 0.25rem 0 0;
    color: var(--muted);
    font-size: var(--font-size-sm);
  }
  .mobile-section h2 {
    margin: 0 0 0.55rem;
    font-size: var(--font-size-sm);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }
  .mobile-empty {
    margin: 0;
    color: var(--muted);
    font-size: var(--font-size-sm);
  }
  .mobile-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 0.55rem;
  }
  .mobile-card {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 0.65rem;
    align-items: center;
    padding: 0.75rem 0.8rem;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--card);
  }
  .mobile-card-main {
    display: grid;
    gap: 0.3rem;
    min-width: 0;
  }
  .mobile-card-main strong {
    font-size: var(--font-size);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mobile-ports {
    overflow: hidden;
  }
  .mobile-card .btn {
    min-height: 36px;
    padding: 0 0.85rem;
  }
</style>
