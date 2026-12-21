<script lang="ts">
  import type { LoopState } from "../lib/types";
  import { stateLabel } from "../lib/format";

  let { state }: { state: LoopState } = $props();

  const color: Record<LoopState, string> = {
    setting_up: "blue",
    running: "green",
    paused: "amber",
    completed: "accent",
    halted: "red",
  };
</script>

<span class="pill {color[state]}">
  <span class={["dot", { pulse: state === "running" }]}></span>
  {stateLabel[state]}
</span>
