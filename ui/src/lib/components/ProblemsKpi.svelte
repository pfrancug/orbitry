<script lang="ts">
  import { onMount, tick } from "svelte";
  import { goto } from "$app/navigation";
  import { dash, visibleWarnings } from "$lib/dashboard.svelte";
  import { formatCheckedAt, problemItems, runExitLabel, type ProblemItem } from "$lib/format";
  import { t } from "$lib/i18n.svelte";
  import { openRun, runState, selectPart } from "$lib/runs.svelte";
  import Icon from "./Icon.svelte";

  const DIALOG_ID = "overview-problems-dialog";
  const TITLE_ID = "overview-problems-title";

  let open = $state(false);
  let kpiBtn = $state<HTMLButtonElement | undefined>(undefined);
  let dialogEl = $state<HTMLDivElement | undefined>(undefined);
  let closeBtn = $state<HTMLButtonElement | undefined>(undefined);

  // One derivation for the KPI count and the dialog rows: deduplicated
  // error/warning warnings from both payloads (fixes the corrupt_* double
  // count), failed runs, and running health-fail runs without a health
  // warning. Info-severity warnings and ignored projects stay out.
  const items = $derived(
    problemItems(
      visibleWarnings([...(runState.warnings ?? []), ...(dash.warnings ?? [])]),
      runState.runs,
      dash.groups,
    ),
  );
  const danger = $derived(items.some((item) => item.severity === "error"));
  const scanLabel = $derived(dash.scan?.scannedAt ? formatCheckedAt(dash.scan.scannedAt) : "");

  const dataItems = $derived(items.filter((item) => item.source === "data"));
  const appItems = $derived(items.filter((item) => item.source !== "data"));

  type ProblemGroup = { label: string; items: ProblemItem[] };
  const groups = $derived.by<ProblemGroup[]>(() => {
    const order: string[] = [];
    const map = new Map<string, ProblemItem[]>();
    for (const item of appItems) {
      const list = map.get(item.projectLabel);
      if (list) list.push(item);
      else {
        order.push(item.projectLabel);
        map.set(item.projectLabel, [item]);
      }
    }
    return order.map((label) => ({ label, items: map.get(label) ?? [] }));
  });

  function relativeAge(ts: number | null | undefined): string {
    if (!ts) return "";
    const seconds = Math.max(0, Math.floor((Date.now() - ts) / 1000));
    if (seconds < 60) return t("chrome.justNow");
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return t("chrome.ageMinutes", { count: minutes });
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return t("chrome.ageHours", { count: hours });
    return t("chrome.ageDays", { count: Math.floor(hours / 24) });
  }

  function runFor(item: ProblemItem) {
    return item.runId ? runState.runs.find((run) => run.id === item.runId) : undefined;
  }

  /** Freshness per row: warnings are re-evaluated every poll; run-derived
   * items carry their own timestamps. */
  function freshness(item: ProblemItem): string {
    const run = runFor(item);
    if (item.code === "failed_run" && run) {
      const ended = relativeAge(run.endedAt ?? item.at);
      const exit = runExitLabel(run, t);
      return ended ? `${exit} · ${ended}` : exit;
    }
    if (item.code === "health_fail" && run?.health?.checkedAt) {
      return t("alerts.problems.checked", { time: formatCheckedAt(run.health.checkedAt) });
    }
    if (item.source === "data") return "";
    return scanLabel
      ? `${t("alerts.problems.stillPresent")} · ${t("alerts.problems.scanAt", { time: scanLabel })}`
      : t("alerts.problems.stillPresent");
  }

  function kindLabel(item: ProblemItem): string {
    const parts = [item.code];
    if (item.partLabel) parts.push(item.partLabel);
    if (item.script) parts.push(item.script);
    return parts.join(" · ");
  }

  function navigable(item: ProblemItem): boolean {
    return item.source !== "data" && Boolean(item.runId || item.partId);
  }

  async function openDialog() {
    open = true;
    await tick();
    closeBtn?.focus();
  }

  function closeDialog(refocus = true) {
    open = false;
    if (refocus) kpiBtn?.focus();
  }

  function toggle() {
    if (open) closeDialog(false);
    else void openDialog();
  }

  function focusablesIn(el: HTMLElement | undefined): HTMLElement[] {
    if (!el) return [];
    return [
      ...el.querySelectorAll<HTMLElement>(
        'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
      ),
    ].filter((node) => node.offsetParent !== null || node === document.activeElement);
  }

  function onDialogKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.stopPropagation();
      event.preventDefault();
      closeDialog(true);
      return;
    }
    if (event.key !== "Tab") return;
    const focusables = focusablesIn(dialogEl);
    if (!focusables.length) {
      event.preventDefault();
      dialogEl?.focus();
      return;
    }
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    const active = document.activeElement as HTMLElement | null;
    if (event.shiftKey) {
      if (active === first || !dialogEl?.contains(active)) {
        event.preventDefault();
        last.focus();
      }
    } else if (active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  function onLayerClick(event: MouseEvent) {
    if (event.target === event.currentTarget) closeDialog(true);
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape" && open) closeDialog(true);
  }

  /** Item click: run-backed problems open that run's logs; a part-only
   * warning selects the app (details/logs); data problems never navigate. */
  function openItem(item: ProblemItem) {
    if (item.source === "data") return;
    if (item.runId) {
      const run = runFor(item);
      closeDialog(false);
      if (run) openRun(run.id, false);
      void goto("/logs?run=" + encodeURIComponent(item.runId));
      return;
    }
    if (!item.partId) return;
    selectPart(item.partId, item.script ?? undefined, true);
    const id = runState.selectedId;
    closeDialog(false);
    if (id) void goto("/logs?run=" + encodeURIComponent(id));
  }

  onMount(() => {
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
</script>

{#if items.length}
  <div class="kpi-problems">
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
      aria-controls={open ? DIALOG_ID : undefined}
      onclick={toggle}
    >
      <span class="kpi-label"><Icon name="alert" size={14} /> {t("overview.kpi.issues")}</span>
      <b>{items.length}</b>
      <em>{t("overview.kpi.issuesSub")}</em>
      <span class="chevron kpi-chevron" class:open aria-hidden="true"></span>
    </button>

    {#if open}
      <div class="problems-modal-layer" role="presentation" onclick={onLayerClick}>
        <div
          id={DIALOG_ID}
          bind:this={dialogEl}
          class="problems-dialog"
          role="dialog"
          aria-modal="true"
          aria-labelledby={TITLE_ID}
          tabindex="-1"
          onkeydown={onDialogKeyDown}
        >
          <header class="problems-dialog-head">
            <h2 id={TITLE_ID}>
              {t("alerts.problems.title")}
              <span class="problems-count" data-problems-count>{items.length}</span>
            </h2>
            <button
              bind:this={closeBtn}
              class="icon-btn ghost"
              type="button"
              title={t("common.close")}
              aria-label={t("common.close")}
              onclick={() => closeDialog(true)}
            >
              <Icon name="close" size={14} />
            </button>
          </header>

          <div class="problems-dialog-body">
            {#if dataItems.length}
              <section class="problems-group" data-problem-group={t("alerts.problems.dataGroup")}>
                <h3>
                  {t("alerts.problems.dataSection")}
                  <span class="muted">{dataItems.length}</span>
                </h3>
                <ul class="warning-list flat">
                  {#each dataItems as item (item.key)}
                    <li class="warning-item sev-{item.severity}" data-problem-item data-problem-code={item.code}>
                      <span class="problem-sev" class:danger={item.severity === "error"} aria-hidden="true">
                        <Icon name="alert" size={12} />
                      </span>
                      <div class="warning-copy">
                        {#if item.corruptLabel}
                          <strong>{item.corruptLabel}</strong>
                          <span>{item.message}</span>
                        {:else}
                          <strong>{item.message}</strong>
                        {/if}
                        {#if item.hint}
                          <span class="hint">{item.hint}</span>
                        {/if}
                        <span class="hint problem-kind">{kindLabel(item)}</span>
                      </div>
                    </li>
                  {/each}
                </ul>
              </section>
            {/if}

            {#each groups as group (group.label)}
              <section class="problems-group" data-problem-group={group.label}>
                <h3>
                  {group.label}
                  <span class="muted">{group.items.length}</span>
                </h3>
                <ul class="warning-list flat">
                  {#each group.items as item (item.key)}
                    {@const fresh = freshness(item)}
                    <li class="problem-row-wrap">
                      {#if navigable(item)}
                        <button
                          class="warning-item problem-row sev-{item.severity}"
                          type="button"
                          data-problem-item
                          data-problem-code={item.code}
                          aria-label={item.runId
                            ? `${item.message} — ${t("alerts.problems.openLogs")}`
                            : `${item.message} — ${t("alerts.openDetails")}`}
                          onclick={() => openItem(item)}
                        >
                          <span class="problem-sev" class:danger={item.severity === "error"} aria-hidden="true">
                            <Icon name="alert" size={12} />
                          </span>
                          <div class="warning-copy">
                            <strong>{item.message}</strong>
                            {#if item.hint}
                              <span class="hint">{item.hint}</span>
                            {/if}
                            <span class="hint problem-kind">{kindLabel(item)}</span>
                            <span class="hint problem-fresh">
                              {#if item.port}{t("overview.col.port")} {item.port} · {/if}{fresh}
                            </span>
                          </div>
                          <span class="chevron problem-chevron" aria-hidden="true"></span>
                        </button>
                      {:else}
                        <div class="warning-item sev-{item.severity}" data-problem-item data-problem-code={item.code}>
                          <span class="problem-sev" class:danger={item.severity === "error"} aria-hidden="true">
                            <Icon name="alert" size={12} />
                          </span>
                          <div class="warning-copy">
                            <strong>{item.message}</strong>
                            {#if item.hint}
                              <span class="hint">{item.hint}</span>
                            {/if}
                            <span class="hint problem-kind">{kindLabel(item)}</span>
                            <span class="hint problem-fresh">
                              {#if item.port}{t("overview.col.port")} {item.port} · {/if}{fresh}
                            </span>
                          </div>
                        </div>
                      {/if}
                    </li>
                  {/each}
                </ul>
              </section>
            {/each}
          </div>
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
