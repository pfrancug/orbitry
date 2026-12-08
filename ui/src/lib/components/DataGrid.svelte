<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    label,
    cols,
    hideCol = null,
    head,
    children,
  }: {
    label: string;
    cols: string;
    /** 1-based column hidden at narrow widths, or null to hide none. */
    hideCol?: number | null;
    head: Snippet;
    children: Snippet;
  } = $props();
</script>

<div
  class="grid-table data-table"
  role="table"
  aria-label={label}
  style="--cols: {cols}"
  data-hide-col={hideCol ?? undefined}
>
  <div class="grid-head" role="row">
    {@render head()}
  </div>
  {@render children()}
</div>
