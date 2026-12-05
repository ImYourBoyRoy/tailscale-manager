<!-- ./src/lib/ui/BrandMark.svelte -->
<!-- The app mark (3x3 node grid). Same artwork as src-tauri/icons/icon.svg, drawn in currentColor. -->
<script lang="ts">
  interface Props {
    size?: number;
  }
  let { size = 22 }: Props = $props();
</script>

<svg viewBox="0 0 24 24" width={size} height={size} aria-hidden="true" focusable="false">
  <g fill="currentColor">
    <circle cx="5" cy="5" r="2.4" /><circle cx="12" cy="5" r="2.4" /><circle cx="19" cy="5" r="2.4" />
    <circle cx="5" cy="12" r="2.4" opacity=".38" /><circle cx="12" cy="12" r="2.4" /><circle cx="19" cy="12" r="2.4" opacity=".38" />
    <circle cx="5" cy="19" r="2.4" /><circle cx="12" cy="19" r="2.4" opacity=".38" /><circle cx="19" cy="19" r="2.4" />
  </g>
</svg>
