<script lang="ts">
  import { api } from "../lib/api.svelte";
  import { go } from "../lib/router.svelte";
  import { defaultGuardrails, type Project } from "../lib/types";
  import { emptyThreadOptions, normalizeGuardrails } from "../lib/guardrails";
  import GuardrailsEditor from "../components/GuardrailsEditor.svelte";
  import ThreadOptionsEditor from "../components/ThreadOptionsEditor.svelte";

  let projects = $state<Project[]>([]);
  let projectsError = $state<string | null>(null);
  let name = $state("");
  let projectId = $state("");
  let brief = $state("");
  let skipSetup = $state(false);
  let guardrails = $state(defaultGuardrails());
  let threadOptions = $state({ ...emptyThreadOptions(), runtime_mode: "full-access" });
  let submitting = $state(false);
  let error = $state<string | null>(null);

  $effect(() => {
    api
      .projects()
      .then((p) => (projects = p))
      .catch((e) => (projectsError = e.message));
  });

  const project = $derived(projects.find((p) => p.id === projectId));
  const valid = $derived(name.trim().length > 0 && projectId.length > 0);

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    submitting = true;
    error = null;
    try {
      const l = await api.create({
        name: name.trim(),
        project_id: projectId,
        brief,
        guardrails: normalizeGuardrails(guardrails),
        thread_options: threadOptions,
        skip_setup: skipSetup,
      });
      go(`/loops/${l.id}`);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      submitting = false;
    }
  }
</script>

<form class="stack" onsubmit={submit}>
  <div>
    <a href="#/" class="small">← Loops</a>
    <h1>New loop</h1>
  </div>

  <div class="card">
    <div class="card-header"><h2>What should this loop work on?</h2></div>
    <div class="card-body stack">
      <div class="form-grid">
        <label class="field">
          <span>Name</span>
          <!-- svelte-ignore a11y_autofocus -->
          <input type="text" placeholder="payments-refactor" bind:value={name} autofocus />
        </label>
        <label class="field">
          <span>Project</span>
          <select bind:value={projectId}>
            <option value="" disabled>Choose a t3code project…</option>
            {#each projects as p (p.id)}
              <option value={p.id}>{p.title}</option>
            {/each}
          </select>
          {#if project}<span class="hint mono">{project.workspace_root}</span>{/if}
          {#if projectsError}<span class="hint" style="color:var(--red)">{projectsError}</span>{/if}
        </label>
      </div>
      <label class="field">
        <span>Brief</span>
        <textarea
          rows="5"
          placeholder="What you want to achieve. The setup agent turns this into goals, milestones and tasks together with you."
          bind:value={brief}
        ></textarea>
      </label>
      <label class="checkbox">
        <input type="checkbox" bind:checked={skipSetup} />
        <span>
          Skip setup: the project already has a <code>.t3loop/</code> plan
          <span class="hint" style="display:block">The loop starts iterating right away if the plan is valid.</span>
        </span>
      </label>
    </div>
  </div>

  <div class="card">
    <div class="card-header"><h2>Guardrails</h2></div>
    <div class="card-body"><GuardrailsEditor bind:value={guardrails} /></div>
  </div>

  <div class="card">
    <div class="card-header"><h2>Agent threads</h2></div>
    <div class="card-body"><ThreadOptionsEditor bind:value={threadOptions} /></div>
  </div>

  {#if error}<div class="alert error">{error}</div>{/if}

  <div class="row" style="justify-content:flex-end">
    <a class="btn ghost" href="#/">Cancel</a>
    <button class="btn primary" type="submit" disabled={!valid || submitting}>
      {submitting ? "Creating…" : skipSetup ? "Create and start" : "Create and start setup"}
    </button>
  </div>
</form>
