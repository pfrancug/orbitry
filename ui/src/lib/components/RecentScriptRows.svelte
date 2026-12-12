<script lang="ts">
  import { dash, startBlockReason } from "$lib/dashboard.svelte";
  import { findPart, formatUptime, groupNameFor, partTitle } from "$lib/format";
  import { t } from "$lib/i18n.svelte";
  import { MAX_RECENT, RECENT_PREVIEW, type RecentScript } from "$lib/recent";
  import { isPending, startScript } from "$lib/runs.svelte";
  import type { ScriptSource } from "$lib/types";
  import Icon from "./Icon.svelte";

  let {
    recent = [],
    now = Date.now(),
    onClearAll,
    onRemoveRecent,
  }: {
    recent?: RecentScript[];
    now?: number;
    onClearAll: () => void;
    onRemoveRecent?: (partId: string, script: string, source?: ScriptSource | null) => void;
  } = $props();

  let expanded = $state(false);

  const items = $derived(recent.slice(0, MAX_RECENT));
  const visible = $derived(expanded ? items : items.slice(0, RECENT_PREVIEW));
  const hiddenCount = $derived(Math.max(0, items.length - RECENT_PREVIEW));

  function recentPartName(item: RecentScript): string {
    const part = findPart(item.partId, dash.groups);
    return part ? partTitle(part) : item.partName;
  }

  function recentGroupName(item: RecentScript): string {
    return groupNameFor(item.partId, dash.groups) || item.groupName || "—";
  }
</script>

{#if items.length > 0}
  <header class="section-head">
    <h2>{t("overview.recentlyUsed")}</h2>
    <button class="btn ghost" type="button" onclick={onClearAll}>{t("overview.clearAll")}</button>
  </header>
  <div class="table-wrap">
    <table class="run-table compact">
      <thead>
        <tr>
          <th>{t("overview.col.project")}</th>
          <th>{t("overview.col.app")}</th>
          <th>{t("overview.col.script")}</th>
          <th>{t("overview.col.used")}</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        {#each visible as item (`${item.partId}::${item.source ?? ""}::${item.script}::${item.at}`)}
          {@const source = item.source}
          <tr>
            <td class="muted">{recentGroupName(item)}</td>
            <td>{recentPartName(item)}</td>
            <td>
              <span class="badge quiet">
                {item.script}{#if item.source === "python"} · {t("script.python")}{/if}
              </span>
            </td>
            <td class="muted">{t("overview.ago", { time: formatUptime(item.at, now) })}</td>
            <td class="row-actions">
              <span title={startBlockReason(item.partId, item.script, undefined, source) ?? `${t("script.start")} ${item.script}`}>
                <button
                  class="icon-btn ghost"
                  type="button"
                  title={startBlockReason(item.partId, item.script, undefined, source) ?? `${t("script.start")} ${item.script}`}
                  disabled={isPending(item.partId, item.script, source) || Boolean(startBlockReason(item.partId, item.script, undefined, source))}
                  onclick={(event) => {
                    event.stopPropagation();
                    startScript(item.partId, item.script, dash.groups, source);
                  }}
                >
                  <Icon name="play" size={12} />
                </button>
              </span>
              <button
                class="icon-btn ghost"
                type="button"
                title={t("overview.clearItem")}
                onclick={() => onRemoveRecent?.(item.partId, item.script, item.source)}
              >×</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if hiddenCount > 0}
    <div class="show-more-row">
      <button class="btn ghost" type="button" onclick={() => (expanded = !expanded)}>
        {expanded ? t("overview.showLess") : t("overview.showMore", { count: hiddenCount })}
      </button>
    </div>
  {/if}
{/if}

<style>
  .show-more-row {
    display: flex;
    justify-content: flex-start;
    margin-top: 8px;
  }
</style>
