<script lang="ts">
  import type { ThreadOptions } from "../lib/types";

  let { value = $bindable() }: { value: ThreadOptions } = $props();

  const modes = [
    { id: "", label: "t3code default" },
    { id: "full-access", label: "Full access" },
    { id: "auto", label: "Auto" },
    { id: "auto-accept-edits", label: "Auto-accept edits" },
    { id: "approval-required", label: "Approval required" },
  ];

  let showSetup = $state(!!(value.setup_model_selection || value.setup_runtime_mode));

  const getModel = (sel: Record<string, unknown> | null) => (sel?.model as string) ?? "";
  const getInstance = (sel: Record<string, unknown> | null) => (sel?.instanceId as string) ?? "";

  function selection(model: string, instance: string): Record<string, unknown> | null {
    if (!model.trim()) return null;
    return instance.trim() ? { model: model.trim(), instanceId: instance.trim() } : { model: model.trim() };
  }
</script>

<div class="stack">
  <p class="hint">
    Iterations should normally run unattended, so <em>Full access</em> is usually what you want. Leave the model empty
    to use the project's default.
  </p>
  <div class="form-grid">
    <label class="field">
      <span>Runtime mode</span>
      <select value={value.runtime_mode ?? ""} onchange={(e) => (value.runtime_mode = e.currentTarget.value || null)}>
        {#each modes as m (m.id)}
          <option value={m.id}>{m.label}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span>Model</span>
      <input
        type="text"
        placeholder="e.g. claude-opus-5-5"
        value={getModel(value.model_selection)}
        onchange={(e) =>
          (value.model_selection = selection(e.currentTarget.value, getInstance(value.model_selection)))}
      />
    </label>
    <label class="field">
      <span>Provider instance</span>
      <input
        type="text"
        placeholder="e.g. claudeAgent, codex"
        value={getInstance(value.model_selection)}
        onchange={(e) => (value.model_selection = selection(getModel(value.model_selection), e.currentTarget.value))}
      />
    </label>
  </div>

  <label class="checkbox">
    <input type="checkbox" bind:checked={showSetup} />
    <span>Use different settings for the setup thread</span>
  </label>
  {#if showSetup}
    <div class="form-grid">
      <label class="field">
        <span>Setup runtime mode</span>
        <select
          value={value.setup_runtime_mode ?? ""}
          onchange={(e) => (value.setup_runtime_mode = e.currentTarget.value || null)}
        >
          {#each modes as m (m.id)}
            <option value={m.id}>{m.id ? m.label : "Same as iterations"}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        <span>Setup model</span>
        <input
          type="text"
          placeholder="Same as iterations"
          value={getModel(value.setup_model_selection)}
          onchange={(e) =>
            (value.setup_model_selection = selection(
              e.currentTarget.value,
              getInstance(value.setup_model_selection),
            ))}
        />
      </label>
      <label class="field">
        <span>Setup provider instance</span>
        <input
          type="text"
          value={getInstance(value.setup_model_selection)}
          onchange={(e) =>
            (value.setup_model_selection = selection(
              getModel(value.setup_model_selection),
              e.currentTarget.value,
            ))}
        />
      </label>
    </div>
  {/if}
</div>
