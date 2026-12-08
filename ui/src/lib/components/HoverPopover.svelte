<script module lang="ts">
  let seq = 0;
</script>

<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    children,
    content,
    disabled = false,
    label = undefined,
  }: {
    children: Snippet;
    content: Snippet;
    disabled?: boolean;
    /** Accessible name for the trigger button (and the dialog). */
    label?: string;
  } = $props();

  const popoverId = `hover-popover-${++seq}`;

  let root = $state<HTMLSpanElement | undefined>(undefined);
  let trigger = $state<HTMLButtonElement | undefined>(undefined);
  let layer = $state<HTMLDivElement | undefined>(undefined);
  let open = $state(false);
  let pinned = $state(false);
  let placed = $state({ top: 0, left: 0, maxHeight: 240 });
  let hideTimer: ReturnType<typeof setTimeout> | null = null;

  function place() {
    if (!trigger || !layer) return;
    const gap = 6;
    const pad = 8;
    const rect = trigger.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    const pop = layer.getBoundingClientRect();
    const width = pop.width || 240;
    const height = Math.min(pop.height || 160, 240);

    let top = rect.bottom + gap;
    let left = rect.left;
    let maxHeight = Math.min(240, vh - pad * 2);

    if (top + height > vh - pad && rect.top - gap - height >= pad) {
      top = rect.top - gap - height;
    } else if (top + height > vh - pad) {
      maxHeight = Math.max(120, vh - pad - top);
    }

    if (left + width > vw - pad) {
      left = Math.max(pad, vw - pad - width);
    }
    if (left < pad) left = pad;

    placed = { top, left, maxHeight };
  }

  function cancelHide() {
    if (hideTimer != null) {
      clearTimeout(hideTimer);
      hideTimer = null;
    }
  }

  function show() {
    if (disabled) return;
    cancelHide();
    open = true;
    queueMicrotask(place);
    requestAnimationFrame(place);
  }

  function hideSoon() {
    if (pinned) return;
    cancelHide();
    hideTimer = setTimeout(() => {
      open = false;
      hideTimer = null;
    }, 160);
  }

  function close(refocus = false) {
    pinned = false;
    open = false;
    cancelHide();
    if (refocus) trigger?.focus();
  }

  function togglePinned(event: MouseEvent) {
    event.stopPropagation();
    if (pinned) {
      close();
      return;
    }
    pinned = true;
    show();
  }

  function onFocusOut(event: FocusEvent) {
    const next = event.relatedTarget as Node | null;
    if (root && next && root.contains(next)) return;
    hideSoon();
  }

  function onRootKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape" && open) {
      event.stopPropagation();
      close(true);
    }
  }

  $effect(() => {
    if (!open) return;
    place();
    const onScroll = () => place();
    const onResize = () => place();
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && root?.contains(target)) return;
      close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && open) close(true);
    };
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onResize);
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onResize);
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  });

  $effect(() => () => cancelHide());
</script>

<span class="hover-popover" bind:this={root}>
  <button
    class="hover-popover-trigger"
    type="button"
    bind:this={trigger}
    {disabled}
    aria-label={label}
    aria-expanded={open}
    aria-haspopup="dialog"
    aria-describedby={popoverId}
    onclick={togglePinned}
    onmouseenter={show}
    onmouseleave={hideSoon}
    onfocusin={show}
    onfocusout={onFocusOut}
    onkeydown={onRootKeyDown}
  >
    {@render children()}
  </button>

  <div
    id={popoverId}
    class="hover-popover-layer"
    bind:this={layer}
    style={`top:${placed.top}px;left:${placed.left}px;max-height:${placed.maxHeight}px`}
    onmouseenter={show}
    onmouseleave={hideSoon}
    onfocusin={show}
    onfocusout={onFocusOut}
    onkeydown={onRootKeyDown}
    role="dialog"
    aria-label={label}
    tabindex="-1"
    hidden={!open}
  >
    {@render content()}
  </div>
</span>

<style>
  .hover-popover {
    display: inline-flex;
    align-items: center;
    position: relative;
  }
  .hover-popover-trigger {
    display: inline-flex;
    align-items: center;
    position: relative;
    padding: 0;
    margin: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .hover-popover-trigger:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: var(--radius-pill);
  }
  .hover-popover-trigger:disabled {
    cursor: default;
  }
  .hover-popover-layer {
    position: fixed;
    z-index: 1000;
    min-width: 240px;
    max-width: min(360px, calc(100vw - 16px));
    overflow: auto;
    overscroll-behavior: contain;
    /* Bridge the gap so moving from the trigger into the popup keeps hover. */
    padding: 10px 8px 8px;
    margin-top: -4px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--line-strong);
    background: var(--surface-popover);
    box-shadow: var(--shadow);
    color: var(--text);
    font-weight: 400;
    letter-spacing: 0;
    text-transform: none;
    white-space: normal;
    font-size: var(--font-size-sm);
  }
  .hover-popover-layer[hidden] {
    display: none;
  }
</style>
