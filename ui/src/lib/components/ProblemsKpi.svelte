<script lang="ts">
  import { onMount, tick } from "svelte";
  import { dash, startBlockReason, visibleWarnings } from "$lib/dashboard.svelte";
  import { formatCheckedAt, problemItems, type ProblemItem, type ProblemSource } from "$lib/format";
  import { t } from "$lib/i18n.svelte";
  import { runState, selectPart } from "$lib/runs.svelte";
  import Icon from "./Icon.svelte";

  let open = $state(false);
  let root = $state<HTMLDivElement | undefined>(undefined);
  let kpiBtn = $state<HTMLButtonElement | undefined>(undefined);
  let popoverEl = $state<HTMLDivElement | undefined>(undefined);
  let closeBtn = $state<HTMLButtonElement | undefined>(undefined);

  const items = $derived(
    problemItems(
      visibleWarnings([...(runState.warnings ?? []), ...(dash.warnings ?? [])]),
      runState.runs,
      dash.groups,
    ),
  );
  const danger = $derived(items.some((item) => item.severity === "error"));
  const scanLabel = $derived(dash.scan?.scannedAt ? formatCheckedAt(dash.scan.scannedAt) : "");

  type ProblemGroup = { label: string; items: ProblemItem[] };
  const groups = $derived.by<ProblemGroup[]>(() => {
    const order: string[] = [];
    const map = new Map<string, ProblemItem[]>();
    for (const item of items) {
      const list = map.get(item.projectLabel);
      if (list) list.push(item);
      else {
        order.push(item.projectLabel);
        map.set(item.projectLabel, [item]);
      }
    }
    return order.map((label) => ({ label, items: map.get(label) ?? [] }));
  });

  function sourceLabel(source: ProblemSource): string {
    if (source === "data") return t("alerts.problems.dataGroup");
    if (source === "run") return t("alerts.problems.sourceRun");
    return t("alerts.problems.sourceScan");
  }

  function hintFor(item: ProblemItem): string | null {
    if (item.hint) return item.hint;
    const script =
      item.script ??
      (item.runId ? (runState.runs.find((run) => run.id === item.runId)?.script ?? null) : null);
    if (item.partId && script) return startBlockReason(item.partId, script);
    return null;
  }

  async function openPopover() {
    open = true;
    await tick();
    closeBtn?.focus();
  }

  function closePopover(refocus = false) {
    open = false;
    if (refocus) kpiBtn?.focus();
  }

  function toggle() {
    if (open) closePopover(false);
    else void openPopover();
  }

  function openItem(item: ProblemItem) {
    if (!item.partId) return;
    selectPart(item.partId, item.script ?? undefined, true);
    closePopover(true);
  }

  function focusablesIn(el: HTMLElement | undefined): HTMLElement[] {
    if (!el) return [];
    return [
      ...el.querySelectorAll<HTMLElement>(
        'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
      ),
    ];
  }

  function onPopoverKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.stopPropagation();
      closePopover(true);
      return;
    }
    if (event.key !== "Tab") return;
    const focusables = focusablesIn(popoverEl);
    if (!focusables.length) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  function onPointerDown(event: PointerEvent) {
    if (!open) return;
    const target = event.target;
    if (target instanceof Node && root?.contains(target)) return;
    closePopover(false);
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape" && open) closePopover(true);
  }

  onMount(() => {
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKey);
    };
  });
</script>

{#if items.length}
  <div class="kpi-problems" bind:this={root}>
    <button
      bind:this={kpiBtn}
      class="kpi kpi-button"
      class:alert={danger || items.length > 0}
      type="button"
      data-problems-kpi
      title={t("alerts.problems.open")}
      aria-label={t("alerts.problems.open")}
      aria-expanded={open}
      aria-haspopup="dialog"
      aria-controls={open ? "overview-problems-popover" : undefined}
      onclick={toggle}
    >
      <span class="kpi-label"><Icon name="alert" size={14} /> {t("overview.kpi.issues")}</span>
      <b>{items.length}</b>
      <em>{t("overview.kpi.issuesSub")}</em>
    </button>
    {#if open}
      <div
        id="overview-problems-popover"
        bind:this={popoverEl}
        class="problems-popover"
        role="dialog"
        tabindex="-1"
        aria-label={t("alerts.problems.title")}
        onkeydown={onPopoverKeyDown}
      >
        <div class="alert-popover-head">
          <strong>{t("alerts.problems.title")}</strong>
          <span class="muted" data-problems-count>{items.length}</span>
          <button
            bind:this={closeBtn}
            class="icon-btn ghost"
            type="button"
            title={t("common.close")}
            aria-label={t("common.close")}
            onclick={() => closePopover(true)}
          >
            <Icon name="close" size={14} />
          </button>
        </div>
        <p class="problems-meta">
          {t("alerts.problems.stillPresent")}{#if scanLabel} · {t("alerts.problems.scanAt", { time: scanLabel })}{/if}
        </p>
        <div class="problems-list">
          {#each groups as group (group.label)}
            <div class="problems-group" data-problem-group={group.label}>
              <h3>{group.label} <span class="muted">{group.items.length}</span></h3>
              <ul class="warning-list flat">
                {#each group.items as item (item.key)}
                  {@const hint = hintFor(item)}
                  {@const at = item.at ? formatCheckedAt(item.at) : ""}
                  <li class="warning-item sev-{item.severity}" data-problem-item>
                    <div class="warning-copy">
                      {#if item.corruptLabel}
                        <strong>{item.corruptLabel}</strong>
                        <span>{item.message}</span>
                      {:else}
                        <strong>{item.message}</strong>
                      {/if}
                      <span class="hint problem-kind">
                        {sourceLabel(item.source)} · {item.code}{#if item.partLabel && item.partLabel !== group.label} · {item.partLabel}{/if}{#if item.script} · {item.script}{/if}
                      </span>
                      {#if item.meta}
                        <span class="hint">{item.meta}</span>
                      {/if}
                      {#if at}
                        <span class="hint">{at}</span>
                      {/if}
                      {#if hint}
                        <span class="hint">{hint}</span>
                      {/if}
                    </div>
                    {#if item.partId}
                      <button class="warning-action" type="button" onclick={() => openItem(item)}>
                        {t("alerts.openDetails")}
                      </button>
                    {/if}
                  </li>
                {/each}
              </ul>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  </div>
{:else}
  <div class="kpi" data-problems-kpi>
    <span class="kpi-label"><Icon name="alert" size={14} /> {t("overview.kpi.issues")}</span>
    <b>0</b>
    <em>{t("overview.kpi.issuesSub")}</em>
  </div>
{/if}
