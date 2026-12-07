<script lang="ts">
  import ProjectRow from "$lib/components/ProjectRow.svelte";
  import { dash, removedProjects, startsLocked } from "$lib/dashboard.svelte";
  import { loadExpanded, toggleExpanded } from "$lib/expand";
  import { groupSearchText } from "$lib/format";
  import { runState } from "$lib/runs.svelte";
  import { t, tPlural } from "$lib/i18n.svelte";
  import type { RepoGroup } from "$lib/types";
  import Icon from "$lib/components/Icon.svelte";

  let expanded = $state<string[]>(loadExpanded());

  const visible = $derived.by(() => {
    const needle = dash.query.trim().toLowerCase();
    if (!needle) return dash.groups;
    return dash.groups
      .map((group) => {
        const groupHit = [group.name, group.folder, group.path, group.git?.branch ?? ""]
          .join(" ")
          .toLowerCase()
          .includes(needle);
        if (groupHit || groupSearchText(group).includes(needle)) {
          if (groupHit) return group;
          const parts = (group.parts ?? []).filter((part) =>
            [
              part.name,
              part.path,
              part.relativePath,
              part.framework ?? "",
              part.role,
              ...(part.scripts ?? []).map((script) => script.name),
            ]
              .join(" ")
              .toLowerCase()
              .includes(needle),
          );
          return parts.length ? { ...group, parts } : null;
        }
        return null;
      })
      .filter((group): group is RepoGroup => group !== null);
  });

  const running = $derived(runState.runs.filter((run) => run.status === "running").length);

  function isOpen(group: RepoGroup): boolean {
    if (dash.query.trim()) return true;
    return expanded.includes(group.id);
  }
</script>

<div class="page-head">
  <div>
    <h1>{t("projects.title")}</h1>
    <p>
      {#if dash.loading && dash.groups.length === 0}
        {t("projects.scanning")}
      {:else if startsLocked() && dash.groups.length === 0}
        {t("projects.verifying")}
      {:else if visible.length === dash.groups.length}
        {tPlural("projects.count", visible.length)}
        {#if running > 0}· {t("projects.running", { count: running })}{/if}
      {:else}
        {tPlural("projects.countFiltered", dash.groups.length, { shown: visible.length, projects: dash.groups.length })}
        {#if running > 0}· {t("projects.running", { count: running })}{/if}
      {/if}
    </p>
  </div>
  <label class="search">
    <Icon name="search" size={15} />
    <span class="sr-only">{t("projects.search")}</span>
    <input bind:value={dash.query} placeholder={t("projects.searchPh")} />
  </label>
</div>

{#if dash.loading && dash.groups.length === 0}
  <div class="project-list">
    {#each Array(8) as _, index (index)}
      <div class="project skeleton"></div>
    {/each}
  </div>
{:else if visible.length === 0 && removedProjects().length === 0}
  <div class="empty-card">
    <strong>{dash.groups.length === 0 ? t("projects.empty") : t("projects.noMatches")}</strong>
    <p>
      {dash.groups.length === 0
        ? t("projects.emptyHint")
        : t("projects.noMatchesHint")}
    </p>
    {#if dash.groups.length === 0}
      <a class="btn primary" href="/settings">{t("projects.openSettings")}</a>
    {/if}
  </div>
{:else}
  <div class="project-list">
    {#each visible as group (group.id)}
      <ProjectRow
        {group}
        open={isOpen(group)}
        ontoggle={() => (expanded = toggleExpanded(expanded, group.id))}
      />
    {/each}
  </div>
  {#if removedProjects().length}
    <section class="section" style="margin-top: 18px;">
      <header class="section-head">
        <h2>{t("projects.removedSinceScan")}</h2>
      </header>
      <div class="project-list">
        {#each removedProjects() as item (item.projectId)}
          <section class="project removed">
            <div class="project-row">
              <div class="project-id">
                <div class="title-row">
                  <h2>{item.project}</h2>
                  <span class="marker removed">{t("common.removed")}</span>
                </div>
                <p class="path">{item.projectId}</p>
              </div>
            </div>
          </section>
        {/each}
      </div>
    </section>
  {/if}
{/if}
