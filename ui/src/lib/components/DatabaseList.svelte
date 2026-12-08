<script lang="ts">
  import { databaseEngineLabel, databaseSourceLabel } from "$lib/format";
  import type { DatabaseInfo } from "$lib/types";

  let {
    databases,
    variant,
  }: {
    databases: DatabaseInfo[];
    variant: "panel" | "popover";
  } = $props();

  function lineFor(db: DatabaseInfo): string {
    const parts = [databaseEngineLabel(db.engine)];
    if (db.port != null) parts.push(`:${db.port}`);
    if (db.path) parts.push(db.path);
    const source = databaseSourceLabel(db.source);
    if (source) parts.push(`· ${source}`);
    if (db.detail) parts.push(`(${db.detail})`);
    return parts.join(" ");
  }
</script>

{#if variant === "panel"}
  <ul class="db-panel-list db-list-panel">
    {#each databases as db, index (`${db.engine}-${db.port ?? ""}-${db.path ?? ""}-${index}`)}
      <li>
        <span class="db-engine">{databaseEngineLabel(db.engine)}</span>
        {#if db.port != null}
          <span class="db-meta">:{db.port}</span>
        {:else if db.path}
          <span class="db-meta path" title={db.path}>{db.path}</span>
        {/if}
        {#if db.host}
          <span class="db-meta">{db.host}</span>
        {/if}
        <span class="db-source" title={db.detail ?? undefined}>
          {databaseSourceLabel(db.source)}{#if db.detail} · {db.detail}{/if}
        </span>
      </li>
    {/each}
  </ul>
{:else}
  <ul class="db-list db-list-popover">
    {#each databases as db, index (`${db.engine}-${db.port ?? ""}-${db.path ?? ""}-${index}`)}
      <li title={lineFor(db)}>
        <span class="db-engine">{databaseEngineLabel(db.engine)}</span>
        {#if db.port != null}
          <span class="db-port">:{db.port}</span>
        {:else if db.path}
          <span class="db-path">{db.path}</span>
        {/if}
        <span class="db-source">{databaseSourceLabel(db.source)}</span>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .db-list-panel {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  .db-list-panel li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 10px;
    font-size: var(--font-size-sm);
    min-width: 0;
  }
  .db-list-panel .db-engine {
    font-weight: 650;
  }
  .db-meta {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .db-meta.path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }
  .db-list-panel .db-source {
    margin-left: auto;
    color: var(--muted);
    font-size: var(--font-size-xs);
  }
  .db-list-popover {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    display: grid;
    gap: 4px;
  }
  .db-list-popover li {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-size: var(--font-size-sm);
    line-height: 1.35;
    min-width: 0;
  }
  .db-list-popover .db-engine {
    font-weight: 600;
    flex: 0 0 auto;
  }
  .db-port {
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }
  .db-path {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .db-list-popover .db-source {
    margin-left: auto;
    color: var(--muted);
    font-size: var(--font-size-xs);
    flex: 0 0 auto;
  }
</style>
