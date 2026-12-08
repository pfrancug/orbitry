<script lang="ts">
  import { onMount } from "svelte";
  import { page } from "$app/stores";
  import { fly } from "svelte/transition";
  import "../app.css";
  import AlertStrip from "$lib/components/AlertStrip.svelte";
  import ControlPanel from "$lib/components/ControlPanel.svelte";
  import Icon from "$lib/components/Icon.svelte";
  import MobileHome from "$lib/components/MobileHome.svelte";
  import ScanBanner from "$lib/components/ScanBanner.svelte";
  import ScanProgress from "$lib/components/ScanProgress.svelte";
  import AutostartToast from "$lib/components/AutostartToast.svelte";
  import UpdateBanner from "$lib/components/UpdateBanner.svelte";
  import UpdateOverlay from "$lib/components/UpdateOverlay.svelte";
  import Sidebar from "$lib/components/Sidebar.svelte";
  import { armAutoDismiss } from "$lib/autoDismiss.svelte";
  import { bannerMessage, dash, dismissBanner, refreshAll } from "$lib/dashboard.svelte";
  import { refreshModels } from "$lib/models.svelte";
  import { refreshTools } from "$lib/tools.svelte";
  import { initLocale, t } from "$lib/i18n.svelte";
  import { migrateClientStorage } from "$lib/storage";
  import { refreshVersion, startUpdatePolling, updateInProgress } from "$lib/update.svelte";
  import { findPart } from "$lib/format";
  import { closePanel, refreshRuns, runState, startScanProgressEvents } from "$lib/runs.svelte";
  import { refreshMetrics } from "$lib/metrics.svelte";

  let { children } = $props();
  let sidebarCollapsed = $state(false);
  let bannerEl = $state<HTMLElement | undefined>(undefined);
  let mobile = $state(false);
  const bannerText = $derived(bannerMessage());
  const isLogin = $derived($page.url.pathname.startsWith("/login"));
  $effect(() => {
    if (!bannerText) return;
    return armAutoDismiss(bannerEl, {
      ms: 10_000,
      dismiss: () => dismissBanner(),
    });
  });

  const selectedPart = $derived(
    runState.selectedPartId ? findPart(runState.selectedPartId, dash.groups) ?? null : null,
  );

  function loadSidebar() {
    try {
      sidebarCollapsed = localStorage.getItem("orbitry.sidebarCollapsed") === "1";
    } catch {
      sidebarCollapsed = false;
    }
  }

  function toggleSidebar() {
    sidebarCollapsed = !sidebarCollapsed;
    try {
      localStorage.setItem("orbitry.sidebarCollapsed", sidebarCollapsed ? "1" : "0");
    } catch {
      // Private mode can block storage.
    }
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape" && runState.panelOpen) closePanel();
  }

  function scanAge(ms: number) {
    const seconds = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (seconds < 60) return t("chrome.justNow");
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return t("chrome.ageMinutes", { count: minutes });
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return t("chrome.ageHours", { count: hours });
    const days = Math.floor(hours / 24);
    if (days < 14) return t("chrome.ageDays", { count: days });
    return new Date(ms).toLocaleDateString();
  }

  function panelFly(node: Element) {
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    return fly(node, reduce ? { duration: 0, x: 0, y: 0 } : { duration: 200, x: 32, y: 0 });
  }

  onMount(() => {
    loadSidebar();
    const mq = window.matchMedia("(max-width: 720px)");
    const syncMobile = () => {
      mobile = mq.matches;
    };
    syncMobile();
    mq.addEventListener("change", syncMobile);
    refreshAll()
      .catch(() => {
        // refreshAll already stores the error.
      })
      .finally(() => {
        dash.loading = false;
      });
    migrateClientStorage();
    initLocale();
    void refreshVersion();
    startUpdatePolling();
    void refreshTools();
    void refreshModels();
    void refreshMetrics();
    const timer = setInterval(() => {
      refreshRuns().catch(() => {
        // Keep the last known process list if a poll fails.
      });
      void refreshMetrics();
    }, 2000);
    const versionTimer = setInterval(() => {
      void refreshVersion();
    }, 60000);
    window.addEventListener("keydown", onKey);
    const stopScanProgress = startScanProgressEvents();
    return () => {
      stopScanProgress();
      clearInterval(timer);
      clearInterval(versionTimer);
      window.removeEventListener("keydown", onKey);
      mq.removeEventListener("change", syncMobile);
    };
  });

</script>

{#if isLogin}
  {@render children()}
{:else if mobile}
  <div class="mobile-shell">
    <div class="toast-stack mobile-toasts">
      <UpdateBanner />
      <AutostartToast />
    </div>
    {#if updateInProgress()}
      <UpdateOverlay />
    {/if}
    <main class="mobile-pane" data-main-scroll>
      <MobileHome />
    </main>
  </div>
{:else}
  <div
    class="app-shell"
    class:sidebar-collapsed={sidebarCollapsed}
    class:panel-open={runState.panelOpen}
  >
    <Sidebar collapsed={sidebarCollapsed} ontoggle={toggleSidebar} />

    <div class="main-column">
      <header class="chrome">
        <div class="chrome-spacer"></div>
        {#if runState.scanProgress}
          <ScanProgress />
        {:else if dash.scan}
          <div
            class="scan-pill"
            class:scanning={dash.scan.state === "scanning"}
            class:stale={dash.scan.stale}
            title={dash.scan.error ?? ""}
          >
            <span class="scan-dot" aria-hidden="true"></span>
            {#if dash.scan.state === "scanning" && dash.scan.stale && dash.scan.scannedAt}
              {t("chrome.cachedVerifying", { time: scanAge(dash.scan.scannedAt) })}
            {:else if dash.scan.state === "scanning"}
              {t("chrome.scanning")}
            {:else if dash.scan.state === "cached" && dash.scan.scannedAt}
              {t("chrome.cachedScanned", { time: scanAge(dash.scan.scannedAt) })}
            {:else if dash.scan.error}
              {t("chrome.scanFailed")}
            {/if}
          </div>
        {/if}
        <AlertStrip />
        <button
          class="icon-btn ghost"
          type="button"
          disabled={dash.refreshing || dash.loading}
          onclick={() => refreshAll(true)}
          title={t("chrome.refresh")}
        >
          <Icon name="refresh" />
          <span class="btn-label">{dash.refreshing || dash.scan?.state === "scanning" ? t("chrome.verifying") : t("chrome.refresh")}</span>
        </button>
      </header>

      <div class="notice-layer">
        {#if bannerText}
          <div class="banner" role="status" bind:this={bannerEl}>
            <span>{bannerText}</span>
            <button class="icon-btn ghost" type="button" title={t("common.close")} onclick={dismissBanner}>
              <Icon name="close" size={14} />
            </button>
          </div>
        {/if}
        <ScanBanner />
      </div>
      <div class="toast-stack">
        <UpdateBanner />
        <AutostartToast />
      </div>
      {#if updateInProgress()}
        <UpdateOverlay />
      {/if}

      <div class="workspace">
        <main class="list-pane" data-main-scroll>
          {@render children()}
        </main>
        {#if runState.panelOpen}
          <div class="control-panel-wrap" transition:panelFly>
            <ControlPanel part={selectedPart} />
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .toast-stack {
    position: fixed;
    /* Keep notices over the app column, not out in the margin past the
       1920px shell cap. Below the cap this is the usual 1.1rem. */
    right: max(1.1rem, calc(100vw - var(--app-max-width) + 1.1rem));
    bottom: 1.1rem;
    z-index: 60;
    display: flex;
    flex-direction: column-reverse;
    gap: 0.65rem;
    pointer-events: none;
    width: min(26rem, calc(100vw - 2rem));
  }
  .mobile-shell {
    height: 100%;
    height: 100dvh;
    background: var(--bg);
    color: var(--text);
  }
  .mobile-pane {
    height: 100%;
    overflow: auto;
    overscroll-behavior: contain;
  }
  .mobile-toasts {
    left: 0.75rem;
    right: 0.75rem;
    width: auto;
  }
  @media (max-width: 720px) {
    .toast-stack {
      left: 0.75rem;
      right: 0.75rem;
      width: auto;
    }
  }
</style>
