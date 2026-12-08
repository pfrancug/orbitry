<script lang="ts">
  import { databaseEngineLabel, databaseSummary, partDatabases } from "$lib/format";
  import { t } from "$lib/i18n.svelte";
  import type { DatabaseInfo, ProjectPart } from "$lib/types";
  import Icon from "./Icon.svelte";
  import HoverPopover from "./HoverPopover.svelte";
  import DatabaseList from "./DatabaseList.svelte";

  let {
    part = null,
    databases = null,
  }: {
    part?: ProjectPart | null;
    databases?: DatabaseInfo[] | null;
  } = $props();

  const items = $derived(
    (databases && databases.length ? databases : part ? partDatabases(part) : []).slice(0, 6),
  );
  const engines = $derived(
    [...new Set(items.map((db) => databaseEngineLabel(db.engine)))].slice(0, 3),
  );
  const label = $derived(
    engines.length === 0
      ? t("db.badge")
      : engines.length === 1
        ? engines[0]
        : `${engines[0]}+${engines.length - 1}`,
  );
  const title = $derived(
    items.length
      ? items.map((db) => databaseSummary(db)).join(", ")
      : t("db.badge"),
  );

</script>

{#if items.length}
  <HoverPopover label={title}>
    {#snippet children()}
      <span class="tag-badge db-badge">
        <Icon name="db" size={11} />
        {label}
      </span>
    {/snippet}
    {#snippet content()}
      <strong>{t("db.title")}</strong>
      <DatabaseList databases={items} variant="popover" />
    {/snippet}
  </HoverPopover>
{/if}

<style>
  :global(.hover-popover-layer) strong {
    display: block;
    font-size: var(--font-size-sm);
  }
</style>
