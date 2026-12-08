<script lang="ts">
  import { dash } from "$lib/dashboard.svelte";
  import {
    databaseEngineLabel,
    databaseSourceLabel,
    fmtBytes,
    groupDatabases,
  } from "$lib/format";
  import { i18n, t, tPlural } from "$lib/i18n.svelte";
  import DataGrid from "$lib/components/DataGrid.svelte";
  import type { DatabaseInfo, RepoGroup } from "$lib/types";

  const locale = $derived(i18n.locale);

  type DbRow = DatabaseInfo & { key: string };
  type ProjectBucket = {
    id: string;
    name: string;
    path: string;
    databases: DbRow[];
    totalBytes: number | null;
  };

  type SortKey = "project" | "size";
  type SortDir = "asc" | "desc";

  let sortKey = $state<SortKey>("project");
  let sortDir = $state<SortDir>("asc");

  function dbKey(db: DatabaseInfo, index: number): string {
    return `${(db.engine || "").toLowerCase()}|${db.port ?? ""}|${(db.path || "").toLowerCase()}|${db.host ?? ""}|${index}`;
  }

  function sizeOf(db: DatabaseInfo): number | null {
    return typeof db.sizeBytes === "number" && Number.isFinite(db.sizeBytes) ? db.sizeBytes : null;
  }

  function formatSize(bytes: number | null | undefined): string {
    if (bytes == null) return "—";
    return fmtBytes(bytes);
  }

  function buildBuckets(groups: RepoGroup[]): ProjectBucket[] {
    const buckets: ProjectBucket[] = [];
    for (const group of groups) {
      const dbs = groupDatabases(group);
      if (!dbs.length) continue;
      let total: number | null = 0;
      const rows: DbRow[] = dbs.map((db, index) => {
        const size = sizeOf(db);
        if (size == null) total = null;
        else if (total != null) total += size;
        return { ...db, key: dbKey(db, index) };
      });
      buckets.push({
        id: group.id,
        name: group.name,
        path: group.path,
        databases: rows,
        totalBytes: total,
      });
    }
    return buckets;
  }

  function compare(a: ProjectBucket, b: ProjectBucket): number {
    const dir = sortDir === "asc" ? 1 : -1;
    if (sortKey === "size") {
      const av = a.totalBytes ?? -1;
      const bv = b.totalBytes ?? -1;
      return (av - bv) * dir || a.name.localeCompare(b.name);
    }
    return a.name.localeCompare(b.name) * dir;
  }

  function toggleSort(key: SortKey) {
    if (sortKey === key) {
      sortDir = sortDir === "asc" ? "desc" : "asc";
    } else {
      sortKey = key;
      sortDir = key === "size" ? "desc" : "asc";
    }
  }

  function sortIndicator(key: SortKey): string {
    if (sortKey !== key) return "";
    return sortDir === "asc" ? " ↑" : " ↓";
  }

  function locationFor(db: DatabaseInfo): string {
    if (db.port != null) return db.host ? `${db.host}:${db.port}` : `:${db.port}`;
    if (db.path) return db.path;
    if (db.host) return db.host;
    return "—";
  }

  const buckets = $derived(buildBuckets(dash.groups).sort(compare));
  const dbCount = $derived(buckets.reduce((sum, item) => sum + item.databases.length, 0));
</script>

<div class="page-head" data-locale={locale}>
  <div>
    <h1>{t("databases.title")}</h1>
    <p>{t("databases.subtitle")}</p>
  </div>
</div>

{#if dash.loading && !dash.groups.length}
  <div class="skeleton db-skel"></div>
{:else if !buckets.length}
  <p class="muted">{t("databases.empty")}</p>
{:else}
  <div class="db-page">
    <section class="db-summary" aria-label={t("databases.totals")}>
      <div>
        <strong>{buckets.length}</strong>
        <span class="muted">{tPlural("databases.card.project", buckets.length)}</span>
      </div>
      <div>
        <strong>{dbCount}</strong>
        <span class="muted">{tPlural("databases.card.database", dbCount)}</span>
      </div>
    </section>

    <DataGrid
      label={t("databases.title")}
      cols="minmax(10rem, 1.35fr) 6.75rem 5.5rem minmax(8rem, 1.4fr)"
      hideCol={3}
    >
      {#snippet head()}
        <div role="columnheader">
          <button type="button" class="sort-btn" class:active={sortKey === "project"} onclick={() => toggleSort("project")}>
            {t("databases.col.project")}{sortIndicator("project")}
          </button>
        </div>
        <div class="num" role="columnheader">
          <button type="button" class="sort-btn num" class:active={sortKey === "size"} onclick={() => toggleSort("size")}>
            {t("databases.col.size")}{sortIndicator("size")}
          </button>
        </div>
        <div role="columnheader">{t("databases.col.source")}</div>
        <div role="columnheader">{t("databases.col.location")}</div>
      {/snippet}
      {#each buckets as bucket (bucket.id)}
        <div class="grid-row project" role="row">
          <div class="cell name project-name" role="cell" title={bucket.path}>
            <span class="project-icon" aria-hidden="true">▦</span>
            <strong>{bucket.name}</strong>
            <span class="project-count">
              {bucket.databases.length}
              {tPlural("databases.card.database", bucket.databases.length)}
            </span>
          </div>
          <div class="cell num tabular" role="cell">{formatSize(bucket.totalBytes)}</div>
          <div class="cell muted" role="cell">—</div>
          <div class="cell muted" role="cell">—</div>
        </div>
        {#each bucket.databases as db (db.key)}
          <div class="grid-row child" role="row">
            <div class="cell name child-name" role="cell">{databaseEngineLabel(db.engine)}</div>
            <div class="cell num tabular" role="cell">{formatSize(sizeOf(db))}</div>
            <div class="cell muted" role="cell">{databaseSourceLabel(db.source) || "—"}</div>
            <div class="cell loc muted" role="cell" title={locationFor(db)}>{locationFor(db)}</div>
          </div>
        {/each}
      {/each}
    </DataGrid>
  </div>
{/if}

<style>
  .db-page {
    display: flex;
    flex-direction: column;
    gap: 1rem;
    padding-bottom: 2rem;
  }
  .db-summary {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--card);
  }
  .db-summary strong {
    display: block;
    font-size: var(--font-size-kpi);
    font-weight: 600;
    letter-spacing: -0.02em;
    line-height: 1.15;
  }
  .db-summary .muted {
    display: block;
    margin-top: 2px;
    font-size: var(--font-size-sm);
    text-transform: lowercase;
  }
  .muted { color: var(--muted); font-size: var(--font-size-sm); }
  .grid-row.project {
    min-height: 40px;
    border-top: 1px solid rgba(255, 255, 255, 0.12);
    background: color-mix(in srgb, var(--accent) 10%, var(--surface-code-raised) 90%);
    box-shadow: inset 3px 0 0 color-mix(in srgb, var(--accent) 70%, transparent);
  }
  .grid-row.project:first-of-type { border-top: 0; }
  .grid-row.child {
    background: transparent;
    min-height: 32px;
  }
  .cell.name { font-weight: 500; }
  .project-name {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 750;
    letter-spacing: -0.015em;
  }
  .project-name strong {
    font-weight: 750;
    font-size: var(--font-size);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .project-icon {
    flex: none;
    width: 1.1rem;
    text-align: center;
    color: color-mix(in srgb, var(--accent) 80%, var(--muted));
    font-size: var(--font-size-sm);
    line-height: 1;
  }
  .project-count {
    flex: none;
    margin-left: auto;
    color: var(--muted);
    font-size: var(--font-size-xs);
    font-weight: 600;
    text-transform: lowercase;
  }
  .child-name {
    font-weight: 500;
    font-size: var(--font-size-sm);
    padding-left: 2rem;
    color: color-mix(in srgb, var(--text) 88%, var(--muted));
  }
  .loc { font-family: var(--mono); font-size: var(--font-size-sm); }
  .db-skel { height: 8rem; }
</style>
