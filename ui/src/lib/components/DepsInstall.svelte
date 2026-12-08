<script lang="ts">
  import { installCommand } from "$lib/format";
  import { t } from "$lib/i18n.svelte";
  import { isPending, runningFor, startInstall } from "$lib/runs.svelte";
  import { dash } from "$lib/dashboard.svelte";
  import type { ProjectPart } from "$lib/types";

  let {
    part,
    variant,
  }: {
    part: ProjectPart;
    variant: "panel" | "popover";
  } = $props();

  const command = $derived(installCommand(part));
  const installLive = $derived(runningFor(part.id, "install"));
  const installPending = $derived(isPending(part.id, "install"));
</script>

{#if variant === "panel"}
  <p class="hint">{t("deps.statusHint", { command })}</p>
  <div class="panel-actions">
    <button
      class="btn"
      type="button"
      disabled={installPending || Boolean(installLive)}
      title={t("deps.explain", { command })}
      onclick={() => startInstall(part.id, dash.groups)}
    >
      {installLive || installPending ? t("deps.installing") : t("deps.install")}
    </button>
  </div>
{:else}
  <strong class="deps-title">{t("deps.status")}</strong>
  <span class="hint deps-hint">{t("deps.statusHint", { command })}</span>
  <button
    class="btn"
    type="button"
    disabled={installPending || Boolean(installLive)}
    title={t("deps.explain", { command })}
    onclick={(event) => {
      event.stopPropagation();
      startInstall(part.id, dash.groups);
    }}
  >
    {installLive || installPending ? t("deps.installing") : t("deps.install")}
  </button>
{/if}

<style>
  .deps-hint {
    display: block;
    margin: 4px 0 8px;
    color: var(--muted);
    font-size: var(--font-size-sm);
    font-weight: 400;
  }
  .deps-title {
    display: block;
    font-size: var(--font-size-sm);
  }
</style>
