<script lang="ts">
  import { armAutoDismiss } from "$lib/autoDismiss.svelte";
  import { dash, dismissAppAutostartToast } from "$lib/dashboard.svelte";
  import { t } from "$lib/i18n.svelte";
  import type { AppAutostartEvent } from "$lib/types";

  const report = $derived(dash.appAutostart);
  const visible = $derived.by(() => {
    const current = report;
    if (!current || current.state !== "done") return false;
    const empty =
      !(current.started?.length || current.skipped?.length || current.blocked?.length || current.failed?.length);
    if (empty) return false;
    return dash.appAutostartDismissedAt !== (current.completedAt ?? null);
  });
  const sticky = $derived((report?.blocked?.length ?? 0) > 0 || (report?.failed?.length ?? 0) > 0);

  let el = $state<HTMLElement | undefined>(undefined);
  $effect(() => {
    if (!visible) return;
    const completedAt = report?.completedAt ?? null;
    return armAutoDismiss(el, {
      ms: sticky ? 10_000 : 6_000,
      dismiss: () => {
        if (dash.appAutostart?.completedAt === completedAt) dismissAppAutostartToast();
      },
    });
  });

  function names(events: AppAutostartEvent[] | undefined): string {
    return (events ?? []).map((event) => event.partName).join(", ");
  }

  function reasonText(event: AppAutostartEvent): string | null {
    if (!event.reasonCode) return null;
    const key = `autostart.reason.${event.reasonCode}`;
    const text = t(key, {
      script: event.script ?? "",
      port: event.port ?? "",
      process: event.process ?? "",
    });
    // `t` returns the key itself for an unknown code: use the raw reason.
    return text === key ? null : text;
  }

  function blockedLine(event: AppAutostartEvent): string {
    if (event.port != null && event.process) {
      return t("toast.autostart.blockedPort", {
        name: event.partName,
        port: event.port,
        process: event.process,
      });
    }
    const reason = reasonText(event) ?? event.reason;
    if (reason) {
      return t("toast.autostart.blockedReason", { name: event.partName, reason });
    }
    return t("toast.autostart.blocked", { name: event.partName });
  }
</script>

{#if visible}
  <aside class="autostart-toast" class:alert={sticky} role="status" bind:this={el}>
    <div class="copy">
      <p><strong>{t("toast.autostart.title")}</strong></p>
      {#if report?.started?.length}
        <p>{t("toast.autostart.started", { names: names(report.started) })}</p>
      {/if}
      {#if report?.skipped?.length}
        <p>{t("toast.autostart.skipped", { names: names(report.skipped) })}</p>
      {/if}
      {#if report?.blocked?.length}
        {#each report.blocked as event (event.partId + String(event.port ?? "") + (event.process ?? ""))}
          <p class="alert-line">{blockedLine(event)}</p>
        {/each}
      {/if}
      {#if report?.failed?.length}
        {#each report.failed as event (event.partId + (event.reason ?? ""))}
          <p class="alert-line">
            {event.reason
              ? t("toast.autostart.failedReason", {
                  name: event.partName,
                  reason: reasonText(event) ?? event.reason,
                })
              : t("toast.autostart.failed", { name: event.partName })}
          </p>
        {/each}
      {/if}
    </div>
    <button class="icon-dismiss" type="button" aria-label={t("common.close")} onclick={dismissAppAutostartToast}>×</button>
  </aside>
{/if}

<style>
  .autostart-toast {
    display: flex;
    align-items: flex-start;
    gap: 0.85rem;
    width: 100%;
    padding: 0.8rem 0.9rem;
    border: 1px solid color-mix(in srgb, var(--accent) 40%, transparent);
    border-radius: var(--radius-lg);
    background: color-mix(in srgb, var(--sidebar) 88%, #000);
    box-shadow: var(--shadow);
    pointer-events: auto;
  }
  .autostart-toast.alert {
    border-color: color-mix(in srgb, var(--warn, var(--danger)) 50%, transparent);
  }
  .copy { min-width: 0; }
  p { margin: 0; font-size: var(--font-size-sm); }
  p + p { margin-top: 0.3rem; }
  .alert-line { color: var(--warn, var(--danger)); }
  .icon-dismiss {
    width: 28px;
    height: 28px;
    border: 0;
    background: transparent;
    color: var(--muted);
    font-size: var(--font-size-title);
    line-height: 1;
    cursor: pointer;
    flex-shrink: 0;
  }
  .icon-dismiss:hover { color: var(--text); }
</style>
