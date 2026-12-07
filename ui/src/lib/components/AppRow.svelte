<script lang="ts">
  import { dash, partMarker, startBlockReason, startWarnReason, visibleWarnings } from "$lib/dashboard.svelte";
  import { allScripts, displayPorts, isJsLike, partDatabases, partTitle, primaryScript, roleLabel, scriptEachKey, scriptLabel, scriptSourceDiffers, warningsForPart } from "$lib/format";
  import { i18n, t } from "$lib/i18n.svelte";
  import { isPending, runningFor, runState, togglePart, toggleScript } from "$lib/runs.svelte";
  import type { ProjectPart } from "$lib/types";
  import PortChips from "./PortChips.svelte";
  import AiBadge from "./AiBadge.svelte";
  import WarningBadge from "./WarningBadge.svelte";
  import DepsBadge from "./DepsBadge.svelte";
  import DbBadge from "./DbBadge.svelte";
  import TechBadge from "./TechBadge.svelte";
  import ResourceChip from "./ResourceChip.svelte";
  import { runMetrics } from "$lib/metrics.svelte";
  import { aiSignalsForProject } from "$lib/models.svelte";

  let { part, marker = null }: { part: ProjectPart; marker?: "new" | "changed" | "removed" | null } = $props();

  const locale = $derived(i18n.locale);
  const flag = $derived(marker ?? partMarker(part.id));

  const selected = $derived(runState.selectedPartId === part.id && runState.panelOpen);
  const live = $derived(runningFor(part.id));
  const ports = $derived(displayPorts(part, runState.runs));
  const warnings = $derived(
    visibleWarnings(warningsForPart(part.id, runState.runs, [...(runState.warnings ?? []), ...(dash.warnings ?? [])])),
  );
  const expected = $derived(!live);
  const scripts = $derived(allScripts(part));
  const primary = $derived(primaryScript(part));
  const activeName = $derived(live?.script ?? primary?.name ?? null);
  const activeScript = $derived(scripts.find((script) => script.name === activeName) ?? primary);
  const missingDeps = $derived(isJsLike(part.kind) && !part.nodeModules);
  const databases = $derived(partDatabases(part));
  const aiSignals = $derived(aiSignalsForProject({ part }));
  const run = $derived(activeName ? runningFor(part.id, activeName) : undefined);
  const pending = $derived(activeName ? isPending(part.id, activeName) : false);
  const blocked = $derived(activeName && !run ? startBlockReason(part.id, activeName) : null);
  const warned = $derived(activeName && !run ? startWarnReason(part.id, activeName) : null);
  const ahkProjectHint = $derived.by(() => {
    const blockedAhk = scripts
      .filter((script) => script.source === "ahk")
      .map((script) => startBlockReason(part.id, script.name))
      .find((reason) => Boolean(reason));
    return blockedAhk ?? null;
  });
  let menuOpen = $state(false);
  let menuRoot = $state<HTMLDivElement | undefined>(undefined);
  let caretBtn = $state<HTMLButtonElement | undefined>(undefined);
  let menuPos = $state({ top: 0, left: 0, maxHeight: undefined as number | undefined });

  function placeMenu() {
    if (!caretBtn) return;
    const rect = caretBtn.getBoundingClientRect();
    const width = 192;
    const pad = 8;
    const gap = 4;
    let left = rect.right - width;
    if (left < pad) left = pad;
    if (left + width > window.innerWidth - pad) {
      left = Math.max(pad, window.innerWidth - pad - width);
    }
    const menu = menuRoot?.querySelector<HTMLElement>(".script-menu");
    const menuHeight = menu?.scrollHeight ?? scripts.length * 36 + 10;
    const spaceBelow = Math.max(0, window.innerHeight - pad - (rect.bottom + gap));
    const spaceAbove = Math.max(0, rect.top - gap - pad);
    let top = rect.bottom + gap;
    let maxHeight: number | undefined;
    if (menuHeight > spaceBelow && menuHeight <= spaceAbove) {
      top = rect.top - gap - menuHeight;
    } else if (menuHeight > spaceBelow && menuHeight > spaceAbove) {
      if (spaceAbove > spaceBelow) {
        maxHeight = spaceAbove;
        top = rect.top - gap - maxHeight;
      } else {
        maxHeight = spaceBelow;
      }
    }
    menuPos = { top, left, maxHeight };
  }

  $effect(() => {
    if (!menuOpen) return;
    placeMenu();
    const onPointer = (event: PointerEvent) => {
      const target = event.target as Node;
      if (menuRoot?.contains(target) || caretBtn?.contains(target)) return;
      menuOpen = false;
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") menuOpen = false;
    };
    const onReposition = () => placeMenu();
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey);
    window.addEventListener("resize", onReposition);
    window.addEventListener("scroll", onReposition, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", onReposition);
      window.removeEventListener("scroll", onReposition, true);
    };
  });
</script>

<div class="app-row" class:selected class:live={Boolean(live)} class:removed={flag === "removed"} data-locale={locale}>
  <span class="badge role role-{part.role}">{roleLabel(part.role)}</span>

  <div class="app-main-wrap">
    <button
      class="app-main"
      type="button"
      onclick={() => togglePart(part.id, live?.script ?? primary?.name)}
    >
      <div class="app-id">
        <div class="app-name">
          <span
            class="status-dot"
            class:on={Boolean(live)}
            title={live ? t("projects.runningLabel") : undefined}
            aria-label={live ? t("projects.runningLabel") : undefined}
          ></span>
          <strong title={part.name}>{partTitle(part)}</strong>
          {#if part.framework && part.kind !== "swift" && part.framework !== "swift" && part.framework !== "xcode" && part.framework !== "xcodegen"}
            <span class="muted framework-tag">{part.framework}</span>
          {/if}
          {#if ahkProjectHint}
            <span class="muted framework-tag" title={ahkProjectHint}>{ahkProjectHint}</span>
          {/if}
        </div>
      </div>
    </button>
    <!-- Tag order: tech (Swift) → AI → DB → deps → warning (last). Badges are
         siblings of the row button (never nested inside it) so their own
         toggle buttons stay keyboard-reachable. -->
    <TechBadge kind={part.kind} />
    <AiBadge signals={aiSignals} />
    {#if databases.length}
      <DbBadge {part} {databases} />
    {/if}
    {#if missingDeps}
      <DepsBadge {part} />
    {/if}
    <WarningBadge {warnings} />
    {#if flag === "new"}<span class="marker new">{t("common.new")}</span>{/if}
    {#if flag === "removed"}<span class="marker removed">{t("common.removed")}</span>{/if}
  </div>

  <span class="port-cell">
    <PortChips ports={ports} health={live?.health ?? null} {expected} {part} script={live?.script} />
  </span>

  <div class="app-status">
    {#if live}
      <span class="res-cell">
        <ResourceChip usage={runMetrics(live.id)} compact />
      </span>
    {/if}
  </div>

  <div class="app-actions">
    {#if !scripts.length}
      <span class="muted">{t("script.noScripts")}</span>
    {:else if activeScript}
      <div class="script-split" bind:this={menuRoot}>
        <!-- Wrapper keeps the disabled reason visible: some browsers skip title on disabled buttons. -->
        <span
          class="script-tip"
          title={blocked ?? warned ?? (run ? `${t("script.stop")} ${scriptLabel(activeScript)}` : `${t("script.start")} ${scriptLabel(activeScript)}`)}
        >
          <button
            class="chip mini script-main scope-{activeScript.scope}"
            class:running={Boolean(run)}
            class:pending
            type="button"
            aria-pressed={Boolean(run)}
            disabled={pending || Boolean(blocked)}
            title={blocked ?? warned ?? (run ? `${t("script.stop")} ${scriptLabel(activeScript)}` : `${t("script.start")} ${scriptLabel(activeScript)}`)}
            onclick={(event) => {
              event.stopPropagation();
              toggleScript(part.id, activeScript.name, dash.groups);
            }}
          >
            {#if run}
              <span class="pulse" aria-hidden="true"></span>
            {:else}
              <span class="play-icon" aria-hidden="true"></span>
            {/if}
            {scriptLabel(activeScript)}
          </button>
        </span>
        {#if scripts.length > 1}
          <button
            class="chip mini script-caret"
            class:open={menuOpen}
            type="button"
            bind:this={caretBtn}
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            title={t("script.more")}
            aria-label={t("script.more")}
            onclick={(event) => {
              event.stopPropagation();
              menuOpen = !menuOpen;
              if (!menuOpen) return;
              queueMicrotask(placeMenu);
            }}
          >
            <span class="caret" aria-hidden="true"></span>
          </button>
          {#if menuOpen}
            <div
              class="script-menu"
              role="menu"
              style={`top:${menuPos.top}px;left:${menuPos.left}px${menuPos.maxHeight !== undefined ? `;max-height:${menuPos.maxHeight}px` : ""}`}
            >
              {#each scripts as script (scriptEachKey(script))}
                {@const itemRun = runningFor(part.id, script.name)}
                {@const itemPending = isPending(part.id, script.name)}
                {@const itemBlocked = !itemRun ? startBlockReason(part.id, script.name) : null}
                <span class="script-tip" title={itemBlocked ?? script.command}>
                  <button
                    type="button"
                    role="menuitem"
                    class:running={Boolean(itemRun)}
                    disabled={itemPending || Boolean(itemBlocked)}
                    title={itemBlocked ?? script.command}
                    onclick={(event) => {
                      event.stopPropagation();
                      menuOpen = false;
                      toggleScript(part.id, script.name, dash.groups);
                    }}
                  >
                    <span>{scriptLabel(script)}</span>
                    {#if itemBlocked}
                      <em class="blocked">{itemBlocked}</em>
                    {:else if script.source === "ahk"}
                      <em>{script.sourceName || "AHK"}</em>
                    {:else if scriptSourceDiffers(script)}
                      <em>{t("script.viaRoot", { name: script.sourceName || t("script.workspace") })}</em>
                    {/if}
                    {#if itemRun}
                      <span class="muted">{t("script.stop")}</span>
                    {/if}
                  </button>
                </span>
              {/each}
            </div>
          {/if}
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  /* Column 2 of the subgrid row: the toggle button shrinks to its content
     (status + name) and the badge popovers sit beside it as siblings. */
  .app-main-wrap {
    grid-column: 2;
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .app-main-wrap .app-main {
    grid-column: auto;
    grid-area: auto;
    flex: 0 1 auto;
    width: auto;
    min-width: 0;
  }
  @media (max-width: 900px) {
    .app-main-wrap {
      grid-area: main;
      grid-column: auto;
    }
    .app-main-wrap .app-main {
      grid-area: auto;
    }
  }
  .script-split {
    position: relative;
    display: inline-flex;
    align-items: stretch;
  }
  .script-tip {
    display: inline-flex;
    align-items: stretch;
    min-width: 0;
  }
  .script-main {
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
  }
  .script-caret {
    border-top-left-radius: 0;
    border-bottom-left-radius: 0;
    border-left-width: 0;
    padding-left: 7px;
    padding-right: 7px;
  }
  .script-split:has(.script-caret) .script-main {
    border-right-color: var(--line-strong);
  }
  .caret {
    width: 0;
    height: 0;
    border-style: solid;
    border-width: 4px 3.5px 0 3.5px;
    border-color: currentColor transparent transparent transparent;
  }
  .script-menu {
    position: fixed;
    z-index: 1200;
    min-width: 12rem;
    max-width: 18rem;
    padding: 4px;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: rgba(16, 16, 22, 0.98);
    box-shadow: var(--shadow);
    display: flex;
    flex-direction: column;
    overflow-y: auto;
  }
  .script-menu .script-tip {
    width: 100%;
  }
  .script-menu button {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
    margin: 0;
    padding: 7px 10px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }
  .script-menu button:hover {
    background: rgba(255, 255, 255, 0.06);
  }
  .script-menu button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .script-menu em {
    font-style: normal;
    color: var(--muted);
    font-size: 11px;
  }
  .script-menu em.blocked {
    color: #f0ab8e;
    max-width: 11rem;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
