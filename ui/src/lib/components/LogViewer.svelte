<script lang="ts">
  import { ansiToHtml } from "$lib/ansi";
  import { logsSocket } from "$lib/api";
  import { t } from "$lib/i18n.svelte";
  import { upsertRun } from "$lib/runs.svelte";
  import type { LogLine, Run } from "$lib/types";

  let { runId }: { runId: string | null } = $props();

  let lines = $state<LogLine[]>([]);
  let scroller = $state<HTMLElement | undefined>(undefined);
  let pinned = $state(true);
  let loading = $state(false);
  let failed = $state(false);
  let retryKey = $state(0);
  let socket: WebSocket | null = null;
  let runStatus = $state<Run["status"] | null>(null);

  $effect(() => {
    const id = runId;
    void retryKey;
    if (!id) {
      socket?.close();
      socket = null;
      lines = [];
      runStatus = null;
      loading = false;
      failed = false;
      return;
    }
    lines = [];
    runStatus = null;
    pinned = true;
    loading = true;
    failed = false;
    const next = logsSocket(id);
    socket = next;
    let intentional = false;
    next.onmessage = (event) => {
      try {
        const message = JSON.parse(event.data as string) as
          | { type: "replay"; run: Run; lines: LogLine[] }
          | (LogLine & { type: "line" })
          | { type: "status"; run: Run };
        if (message.type === "replay") {
          upsertRun(message.run);
          runStatus = message.run.status;
          lines = message.lines;
          loading = false;
          failed = false;
        } else if (message.type === "line") {
          const { type: _type, ...line } = message;
          lines = [...lines, line];
          if (lines.length > 2500) lines = lines.slice(-2000);
        } else if (message.type === "status") {
          upsertRun(message.run);
          runStatus = message.run.status;
        }
      } catch {
        // Ignore a malformed log frame.
      }
    };
    next.onerror = () => {
      if (intentional) return;
      failed = true;
      loading = false;
    };
    next.onclose = () => {
      if (intentional) return;
      failed = true;
      loading = false;
    };
    return () => {
      intentional = true;
      next.close();
      if (socket === next) socket = null;
    };
  });

  $effect(() => {
    lines;
    if (!pinned || !scroller) return;
    requestAnimationFrame(() => {
      if (scroller && pinned) scroller.scrollTop = scroller.scrollHeight;
    });
  });

  function onScroll() {
    if (!scroller) return;
    const distance = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    pinned = distance < 48;
  }

  function resumeAutoScroll() {
    pinned = true;
    requestAnimationFrame(() => {
      if (scroller) scroller.scrollTop = scroller.scrollHeight;
    });
  }

  function retry() {
    loading = true;
    failed = false;
    retryKey += 1;
  }
</script>

<div class="log-viewer">
  {#if failed && lines.length > 0}
    <p class="scroll-hint log-error" role="alert">
      {t("logs.loadError")}
      <button class="btn ghost" type="button" onclick={retry}>{t("logs.retry")}</button>
    </p>
  {/if}
  {#if !pinned}
    <p class="scroll-hint">
      {t("logs.autoScrollPaused")}
      <button class="btn ghost" type="button" onclick={resumeAutoScroll}>{t("logs.resumeAutoScroll")}</button>
    </p>
  {/if}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="log-body"
    role="log"
    aria-label={t("logs.viewerLabel")}
    tabindex="0"
    bind:this={scroller}
    onscroll={onScroll}
  >
    {#if !runId}
      <p class="hint">{t("logs.pick")}</p>
    {:else if lines.length === 0 && failed}
      <p class="hint">{t("logs.loadError")}</p>
      <button class="btn ghost log-state-action" type="button" onclick={retry}>{t("logs.retry")}</button>
    {:else if lines.length === 0 && loading}
      <p class="hint">{t("logs.loading")}</p>
    {:else if lines.length === 0}
      <p class="hint">{runStatus === "running" ? t("logs.noOutputRunning") : t("logs.noOutput")}</p>
    {:else}
      {#each lines as line (line.seq)}
        <div class="log-line stream-{line.stream}">{@html ansiToHtml(line.text)}</div>
      {/each}
    {/if}
  </div>
</div>
