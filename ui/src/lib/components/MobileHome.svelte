<script lang="ts">
  import { bannerMessage, dash, dismissBanner, refreshAll, startBlockReason } from "$lib/dashboard.svelte";
  import {
    displayRunPorts,
    findPart,
    groupNameFor,
    partTitle,
  } from "$lib/format";
  import { i18n, t } from "$lib/i18n.svelte";
  import { excludeRunningRecent, loadRecent, MAX_RECENT, type RecentScript } from "$lib/recent";
  import { isPending, runState, startScript, stopScript } from "$lib/runs.svelte";
  import PortChips from "./PortChips.svelte";
  import ScanProgress from "./ScanProgress.svelte";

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
    excludeRunningRecent(
      recent.filter((item) => findPart(item.partId, dash.groups)),
      running,
    ).slice(0, MAX_RECENT),
  );
  const bannerText = $derived(bannerMessage());
  const hasGroups = $derived(dash.groups.length > 0);
  const loading = $derived(!hasGroups && (dash.loading || dash.refreshing));
  const loadError = $derived(hasGroups ? null : bannerText);

  function retry() {
    dismissBanner();
    void refreshAll(true);
  }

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

  <ScanProgress />

  {#if loadError}
    <div class="empty-card" role="alert">
      <strong>{t("mobile.loadError")}</strong>
      <p>{loadError}</p>
      <button
        class="btn primary"
        type="button"
        disabled={dash.loading || dash.refreshing}
        onclick={retry}
      >
        {dash.refreshing ? t("chrome.verifying") : t("chrome.refresh")}
      </button>
    </div>
  {:else if loading}
    <div aria-busy="true">
      <p class="sr-only" role="status">{t("mobile.loading")}</p>
      <div class="mobile-skeletons" aria-hidden="true">
        {#each [1, 2, 3] as slot (slot)}
          <div class="mobile-skeleton"></div>
        {/each}
      </div>
    </div>
  {:else}
    {#if bannerText}
      <p class="mobile-error" role="alert">{bannerText}</p>
    {/if}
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
              <span class="badge quiet">
                {run.script}{#if run.source === "python"} · {t("script.python")}{/if}
              </span>
              <div class="mobile-ports">
                <PortChips {ports} health={run.health} {part} script={run.script} />
              </div>
            </div>
            <button
              class="btn danger"
              type="button"
              disabled={isPending(run.partId, run.script, run.source)}
              onclick={() => stopScript(run.partId, run.script, run.source)}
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
        {#each recentAvailable as item (`${item.partId}::${item.source ?? ""}::${item.script}::${item.at}`)}
          {@const source = item.source}
          <li class="mobile-card">
            <div class="mobile-card-main">
              <strong>{runLabel(item.partId, item.partName)}</strong>
              <span class="badge quiet">
                {item.script}{#if item.source === "python"} · {t("script.python")}{/if}
              </span>
            </div>
            <span title={startBlockReason(item.partId, item.script, undefined, source) ?? t("script.start")}>
              <button
                class="btn primary"
                type="button"
                disabled={isPending(item.partId, item.script, source) || Boolean(startBlockReason(item.partId, item.script, undefined, source))}
                title={startBlockReason(item.partId, item.script, undefined, source) ?? t("script.start")}
                onclick={() => startScript(item.partId, item.script, dash.groups, source)}
              >
                {t("script.start")}
              </button>
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
  {/if}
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
    font-size: var(--font-size-title);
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
  .mobile-error {
    margin: 0;
    color: var(--danger);
    font-size: var(--font-size);
  }
  .mobile-skeletons {
    display: grid;
    gap: 0.55rem;
  }
  .mobile-skeleton {
    min-height: 3.5rem;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: linear-gradient(90deg, rgba(255,255,255,0.03), rgba(255,255,255,0.08), rgba(255,255,255,0.03));
    background-size: 200% 100%;
    animation: shimmer 1.2s ease infinite;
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
  @media (prefers-reduced-motion: reduce) {
    .mobile-skeleton { animation: none; }
  }
</style>
