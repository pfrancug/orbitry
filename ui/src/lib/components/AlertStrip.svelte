<script lang="ts">
  import { onMount, tick } from "svelte";
  import { dash, visibleWarnings } from "$lib/dashboard.svelte";
  import { t } from "$lib/i18n.svelte";
  import { dedupeWarnings, warningSummaryLabel } from "$lib/format";
  import { runState } from "$lib/runs.svelte";
  import Icon from "./Icon.svelte";
  import WarningList from "./WarningList.svelte";

  let open = $state(false);
  let root = $state<HTMLDivElement | undefined>(undefined);
  let pillBtn = $state<HTMLButtonElement | undefined>(undefined);
  let popoverEl = $state<HTMLDivElement | undefined>(undefined);
  let closeBtn = $state<HTMLButtonElement | undefined>(undefined);

  const warnings = $derived(visibleWarnings(dedupeWarnings([...(runState.warnings ?? []), ...(dash.warnings ?? [])])));
  const danger = $derived(warnings.some((item) => item.severity === "error"));

  async function openPopover() {
    open = true;
    await tick();
    closeBtn?.focus();
  }

  function closePopover(refocus = false) {
    open = false;
    if (refocus) pillBtn?.focus();
  }

  function toggle() {
    if (open) closePopover(false);
    else void openPopover();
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
    const items = focusablesIn(popoverEl);
    if (!items.length) return;
    const first = items[0];
    const last = items[items.length - 1];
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

{#if warnings.length}
  <div class="alert-overlay" class:danger class:warn={!danger} bind:this={root}>
    <button bind:this={pillBtn} class="alert-pill" type="button" onclick={toggle} aria-expanded={open} aria-haspopup="dialog" aria-controls={open ? "alerts-popover" : undefined}>
      <Icon name="alert" size={14} />
      <span class="alert-label">{warningSummaryLabel(warnings)}</span>
      <span class="chevron" class:open aria-hidden="true"></span>
    </button>
    {#if open}
      <div id="alerts-popover" bind:this={popoverEl} class="alert-popover" role="dialog" tabindex="-1" aria-label={t("alerts.title")} onkeydown={onPopoverKeyDown}>
        <div class="alert-popover-head">
          <strong>{t("alerts.title")}</strong>
          <span class="muted">{warnings.length}</span>
          <button bind:this={closeBtn} class="icon-btn ghost" type="button" title={t("common.close")} aria-label={t("common.close")} onclick={() => closePopover(true)}>
            <Icon name="close" size={14} />
          </button>
        </div>
        <div class="alert-popover-list">
          <WarningList {warnings} flat actionable onAction={() => closePopover(true)} />
        </div>
      </div>
    {/if}
  </div>
{/if}
