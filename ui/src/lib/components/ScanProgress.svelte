<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "$lib/i18n.svelte";
  import { runState } from "$lib/runs.svelte";
  import type { ScanAreaKey } from "$lib/types";
  import Icon from "./Icon.svelte";

  const POPOVER_ID = "scan-progress-popover";

  let open = $state(false);
  let pinned = $state(false);
  let root = $state<HTMLDivElement | undefined>(undefined);
  let trigger = $state<HTMLButtonElement | undefined>(undefined);
  let hideTimer: ReturnType<typeof setTimeout> | null = null;

  const progress = $derived(runState.scanProgress);
  const determinate = $derived(
    progress != null &&
      progress.phase === "contents" &&
      progress.catalogsTotal != null &&
      progress.catalogsTotal > 0 &&
      progress.catalogsDone != null,
  );
  const done = $derived(
    progress && progress.catalogsDone != null && progress.catalogsTotal
      ? Math.min(progress.catalogsDone, progress.catalogsTotal)
      : 0,
  );
  const pct = $derived(
    progress?.catalogsTotal ? Math.round((done / progress.catalogsTotal) * 100) : 0,
  );
  const statusText = $derived(
    !progress
      ? ""
      : determinate
        ? t("scanProgress.contents", {
            done,
            total: progress.catalogsTotal ?? 0,
          })
        : t("scanProgress.catalogs", { count: progress.catalogsFound }),
  );

  $effect(() => {
    if (!progress) {
      open = false;
      pinned = false;
    }
  });

  function areaLabel(key: ScanAreaKey): string {
    if (key === "applications") return t("scanProgress.area.applications");
    if (key === "databases") return t("nav.databases");
    return t("nav.models");
  }

  function show() {
    cancelHide();
    open = true;
  }

  function cancelHide() {
    if (hideTimer != null) {
      clearTimeout(hideTimer);
      hideTimer = null;
    }
  }

  function hideSoon() {
    if (pinned) return;
    cancelHide();
    hideTimer = setTimeout(() => {
      open = false;
      hideTimer = null;
    }, 160);
  }

  function close(refocus = false) {
    pinned = false;
    open = false;
    cancelHide();
    if (refocus) trigger?.focus();
  }

  function togglePinned() {
    if (pinned) {
      close();
      return;
    }
    pinned = true;
    show();
  }

  function onFocusOut(event: FocusEvent) {
    const next = event.relatedTarget as Node | null;
    if (next && root?.contains(next)) return;
    hideSoon();
  }

  function onPointerDown(event: PointerEvent) {
    if (!open) return;
    const target = event.target;
    if (target instanceof Node && root?.contains(target)) return;
    close();
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape" && open) close(true);
  }

  onMount(() => {
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKey);
      cancelHide();
    };
  });
</script>

{#if progress}
  <div
    class="scan-progress"
    bind:this={root}
  >
    <button
      class="scan-progress-pill"
      type="button"
      bind:this={trigger}
      aria-expanded={open}
      aria-haspopup="dialog"
      aria-describedby={POPOVER_ID}
      onclick={togglePinned}
      onmouseenter={show}
      onmouseleave={hideSoon}
      onfocusin={show}
      onfocusout={onFocusOut}
    >
      {#if determinate}
        <span
          class="scan-progress-track"
          role="progressbar"
          aria-label={t("scanProgress.detailsTitle")}
          aria-valuemin={0}
          aria-valuemax={progress.catalogsTotal ?? 0}
          aria-valuenow={done}
          aria-valuetext={statusText}
        >
          <span class="scan-progress-fill" style={`width:${pct}%`}></span>
        </span>
      {:else}
        <span class="scan-progress-spinner" aria-hidden="true"></span>
      {/if}
      <span class="scan-progress-text" aria-live="polite">{statusText}</span>
      <span class="scan-progress-chevron" class:open aria-hidden="true">›</span>
    </button>

    <div
      id={POPOVER_ID}
      class="scan-progress-popover"
      role="dialog"
      aria-label={t("scanProgress.detailsTitle")}
      tabindex="-1"
      hidden={!open}
      onmouseenter={show}
      onmouseleave={hideSoon}
      onfocusin={show}
      onfocusout={onFocusOut}
    >
      <div class="scan-progress-head">
        <strong>{statusText}</strong>
        <button
          class="icon-btn ghost"
          type="button"
          title={t("common.close")}
          aria-label={t("common.close")}
          onclick={() => close()}
        >
          <Icon name="close" size={14} />
        </button>
      </div>
      <ul class="scan-progress-areas">
        {#each progress.areas as area (area.key)}
          <li>
            {#if area.state === "done"}
              <span class="area-icon done" aria-hidden="true">✓</span>
            {:else if area.state === "error"}
              <span class="area-icon error" aria-hidden="true">✕</span>
            {:else if area.state === "running"}
              <span class="area-icon area-spinner" aria-hidden="true"></span>
            {:else}
              <span class="area-icon pending" aria-hidden="true"></span>
            {/if}
            <span class="area-label">{areaLabel(area.key)}</span>
            <span class="area-state">
              {t(`scanProgress.state.${area.state}`)} ·
              {t("scanProgress.found", { count: area.found })}
            </span>
            {#if area.state === "error" && area.error}
              <span class="area-error">{area.error}</span>
            {/if}
          </li>
        {/each}
      </ul>
    </div>
  </div>
{/if}

<style>
  .scan-progress {
    position: relative;
    flex: none;
    z-index: 12;
  }
  .scan-progress-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: min(24rem, 42vw);
    height: 28px;
    padding: 0 10px 0 8px;
    border-radius: var(--radius-pill);
    border: 1px solid rgba(251, 191, 36, 0.4);
    background: color-mix(in srgb, var(--sidebar) 75%, rgba(251, 191, 36, 0.2));
    color: var(--warn-text);
    font-size: var(--font-size-sm);
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }
  .scan-progress-pill:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .scan-progress-text {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .scan-progress-spinner {
    flex: 0 0 auto;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid rgba(253, 230, 138, 0.3);
    border-top-color: currentColor;
    animation: scan-progress-spin 0.8s linear infinite;
  }
  .scan-progress-track {
    flex: 0 0 auto;
    width: 72px;
    height: 4px;
    border-radius: var(--radius-pill);
    background: rgba(255, 255, 255, 0.14);
    overflow: hidden;
  }
  .scan-progress-fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
    transition: width 200ms ease;
  }
  .scan-progress-chevron {
    flex: 0 0 auto;
    font-size: var(--font-size);
    line-height: 1;
    transform: rotate(90deg);
    transition: transform 200ms ease;
  }
  .scan-progress-chevron.open {
    transform: rotate(270deg);
  }
  .scan-progress-popover {
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    z-index: 60;
    width: min(320px, calc(100vw - 2rem));
    padding: 10px 12px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--line-strong);
    background: var(--bg-soft);
    box-shadow: var(--shadow);
    color: var(--text);
  }
  .scan-progress-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .scan-progress-head strong {
    font-size: var(--font-size-sm);
    font-weight: 600;
  }
  .scan-progress-areas {
    list-style: none;
    margin: 8px 0 0;
    padding: 8px 0 0;
    border-top: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .scan-progress-areas li {
    display: grid;
    grid-template-columns: 16px minmax(0, 1fr) auto;
    align-items: center;
    gap: 6px;
  }
  .area-icon {
    width: 16px;
    height: 16px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    font-size: var(--font-size-sm);
    line-height: 1;
  }
  .area-icon.done {
    color: var(--ok);
  }
  .area-icon.error {
    color: var(--danger);
  }
  .area-icon.pending {
    border: 1.5px solid var(--muted);
    border-radius: 50%;
    width: 10px;
    height: 10px;
    margin: 0 3px;
  }
  .area-spinner {
    border-radius: 50%;
    border: 2px solid rgba(255, 255, 255, 0.18);
    border-top-color: var(--accent);
    width: 11px;
    height: 11px;
    margin: 0 2px;
    animation: scan-progress-spin 0.8s linear infinite;
  }
  .area-label {
    font-size: var(--font-size-sm);
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .area-state {
    font-size: var(--font-size-sm);
    color: var(--muted);
    white-space: nowrap;
  }
  .area-error {
    grid-column: 1 / -1;
    font-size: var(--font-size-sm);
    color: var(--danger);
    overflow-wrap: anywhere;
  }
  @keyframes scan-progress-spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (max-width: 720px) {
    .scan-progress-pill {
      max-width: min(24rem, calc(100vw - 2rem));
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .scan-progress-spinner,
    .area-spinner {
      animation: none;
    }
    .scan-progress-fill,
    .scan-progress-chevron {
      transition: none;
    }
  }
</style>
