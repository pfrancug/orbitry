<script lang="ts">
  import { installCommand } from "$lib/format";
  import { t } from "$lib/i18n.svelte";
  import type { ProjectPart } from "$lib/types";
  import Icon from "./Icon.svelte";
  import HoverPopover from "./HoverPopover.svelte";
  import DepsInstall from "./DepsInstall.svelte";

  let { part }: { part: ProjectPart } = $props();

  const command = $derived(installCommand(part));
  const title = $derived(t("deps.statusHint", { command }));
</script>

<HoverPopover label={title}>
  {#snippet children()}
    <span class="tag-badge deps-badge">
      <Icon name="alert" size={11} />
      {t("deps.badge")}
    </span>
  {/snippet}
  {#snippet content()}
    <DepsInstall {part} variant="popover" />
  {/snippet}
</HoverPopover>
