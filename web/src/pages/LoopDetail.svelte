<script lang="ts">
  import { api } from "../lib/api.svelte";
  import { go, type Tab } from "../lib/router.svelte";
  import { poll } from "../lib/poll.svelte";
  import { clone, normalizeGuardrails } from "../lib/guardrails";
  import { dateTime, duration, outcomeLabel, relative, scheduleLabel } from "../lib/format";
  import type { Guardrails, Iteration, Outcome, TaskStatus, ThreadOptions } from "../lib/types";
  import StateBadge from "../components/StateBadge.svelte";
  import ProgressBar from "../components/ProgressBar.svelte";
  import GuardrailsEditor from "../components/GuardrailsEditor.svelte";
  import ThreadOptionsEditor from "../components/ThreadOptionsEditor.svelte";

  let { id, tab }: { id: string; tab: Tab } = $props();

  const detail = poll(() => api.loop(id));
  const l = $derived(detail.data?.loop);
  const iterations = $derived([...(detail.data?.iterations ?? [])].reverse());
  const layout = $derived(detail.data?.layout);
  const progress = $derived(layout?.status === "valid" ? layout.progress : null);

  let busy = $state(false);
  let actionError = $state<string | null>(null);

  // Settings form state, initialised once per loaded loop.
  let form = $state<{ name: string; brief: string; guardrails: Guardrails; thread_options: ThreadOptions } | null>(
    null,
  );
  let saved = $state<string | null>(null);
  $effect(() => {
    if (l && (!form || form.name === undefined)) {
      form = {
        name: l.name,
        brief: l.brief,
        guardrails: clone(l.guardrails),
        thread_options: clone(l.thread_options),
      };
    }
  });

  async function act(fn: () => Promise<unknown>) {
    busy = true;
    actionError = null;
    try {
      await fn();
      await detail.reload();
    } catch (e) {
      actionError = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  const control = (a: "pause" | "resume" | "stop") => act(() => api.action(id, a));

  function stop() {
    if (confirm("Stop this loop? The current iteration is still settled if it reports; no new iterations start."))
      control("stop");
  }

  function remove() {
    if (!confirm("Delete this loop from t3loop? Threads in t3code and the .t3loop/ files are not touched.")) return;
    act(async () => {
      await api.remove(id);
      go("/");
    });
  }

  async function saveSettings() {
    if (!form) return;
    const f = form;
    await act(async () => {
      await api.patch(id, { name: f.name, brief: f.brief, thread_options: f.thread_options });
      await api.guardrails(id, normalizeGuardrails(f.guardrails));
      saved = "Saved";
      setTimeout(() => (saved = null), 2500);
    });
  }

  const outcomeColor: Record<Outcome, string> = {
    continue: "green",
    complete: "accent",
    failed: "red",
    manually_settled: "gray",
    abandoned: "red",
  };

  const iterationStatus = (it: Iteration) =>
    it.state === "launching"
      ? "Starting"
      : it.state === "active"
        ? "Working"
        : it.state === "reported"
          ? "Finishing turn"
          : "Done";

  const taskIcon: Record<TaskStatus, string> = { open: "○", in_progress: "◐", done: "●", blocked: "⊘" };

  const milestoneTasks = (mid: string) => progress?.tasks.filter((t) => t.milestone === mid) ?? [];
  const orphanTasks = $derived(progress?.tasks.filter((t) => !t.milestone) ?? []);
</script>

{#if detail.error && !l}
  <div class="alert error">{detail.error}</div>
{:else if !l}
  <p class="muted">Loading…</p>
{:else}
  <div class="stack">
    <div>
      <a href="#/" class="small">← Loops</a>
      <div class="spread header">
        <div class="stack" style="gap:0.35rem">
          <div class="row" style="flex-wrap:wrap">
            <h1>{l.name}</h1>
            <StateBadge state={l.state} />
          </div>
          <div class="muted small mono">{l.workspace_root}</div>
        </div>
        <div class="row actions">
          {#if l.state === "running"}
            <button class="btn" disabled={busy} onclick={() => control("pause")}>Pause</button>
          {/if}
          {#if l.state === "paused" || l.state === "halted"}
            <button class="btn primary" disabled={busy} onclick={() => control("resume")}>Resume</button>
          {/if}
          {#if l.state !== "halted" && l.state !== "completed"}
            <button class="btn danger" disabled={busy} onclick={stop}>Stop</button>
          {/if}
        </div>
      </div>
    </div>

    {#if actionError}<div class="alert error">{actionError}</div>{/if}
    {#if l.last_error}
      <div class="alert error"><strong>Can't reach t3code:</strong> {l.last_error}</div>
    {/if}

    {#if l.state === "setting_up"}
      <div class="alert info">
        {#if l.setup_thread_id}
          <strong>Waiting for setup.</strong> Plan the loop with the setup agent, then <strong>settle the setup thread</strong>
          in t3code to start iterating.
          {#if l.setup_thread_url}<a href={l.setup_thread_url} target="_blank" rel="noreferrer">Open setup thread ↗</a>
          {:else}<span class="mono">Thread {l.setup_thread_id}</span>{/if}
        {:else}
          <strong>Starting the setup thread…</strong>
        {/if}
        {#if l.state_reason?.startsWith("layout invalid")}
          <div style="margin-top:0.35rem">{l.state_reason}</div>
        {/if}
      </div>
    {:else if l.state_reason}
      <div class="alert {l.state === 'halted' ? 'error' : l.state === 'paused' ? 'warn' : 'info'}">
        {l.state_reason}
      </div>
    {/if}

    <div class="stats">
      <div class="card card-body stat">
        <span class="muted small">Progress</span>
        {#if progress}
          <ProgressBar
            done={progress.done}
            in_progress={progress.in_progress}
            blocked={progress.blocked}
            total={progress.tasks.length}
          />
        {:else}
          <span class="muted">—</span>
        {/if}
      </div>
      <div class="card card-body stat">
        <span class="muted small">Iterations</span>
        <strong>
          {iterations.length}{#if l.guardrails.max_iterations}<span class="muted">&nbsp;/ {l.guardrails.max_iterations}</span>{/if}
        </strong>
      </div>
      <div class="card card-body stat">
        <span class="muted small">Failures in a row</span>
        <strong style:color={l.consecutive_failures > 0 ? "var(--red)" : undefined}>
          {l.consecutive_failures}{#if l.guardrails.max_consecutive_failures}<span class="muted"
              >&nbsp;/ {l.guardrails.max_consecutive_failures}</span
            >{/if}
        </strong>
      </div>
      <div class="card card-body stat">
        <span class="muted small">Schedule</span>
        <strong class="small">{scheduleLabel(l.guardrails) ?? "Any time"}</strong>
      </div>
    </div>

    <div class="tabs">
      <button class={{ active: tab === "iterations" }} onclick={() => go(`/loops/${id}/iterations`)}>Iterations</button>
      <button class={{ active: tab === "plan" }} onclick={() => go(`/loops/${id}/plan`)}>Plan</button>
      <button class={{ active: tab === "settings" }} onclick={() => go(`/loops/${id}/settings`)}>Settings</button>
    </div>

    {#if tab === "iterations"}
      <div class="card">
        {#if iterations.length === 0}
          <div class="empty">No iterations yet.</div>
        {:else}
          <table>
            <thead>
              <tr>
                <th style="width:3rem">#</th>
                <th style="width:10rem">Result / thread</th>
                <th>Summary</th>
                <th style="width:9rem">Started</th>
                <th style="width:6rem">Took</th>
                <th style="width:5rem">Thread</th>
              </tr>
            </thead>
            <tbody>
              {#each iterations as it (it.id)}
                <tr>
                  <td class="muted">{it.number}</td>
                  <td>
                    {#if it.state === "finished" && it.outcome}
                      <span class="pill {outcomeColor[it.outcome]}">{outcomeLabel[it.outcome]}</span>
                    {:else}
                      <span class="pill blue"><span class="dot pulse"></span>{iterationStatus(it)}</span>
                    {/if}
                    {#if it.thread_decision}
                      <div class="muted small" style="margin-top:0.35rem">{it.thread_decision}</div>
                    {:else if it.state === "active" && it.fresh_thread}
                      <div class="muted small" style="margin-top:0.35rem">Agent requested a new thread</div>
                    {/if}
                  </td>
                  <td>
                    {#if it.summary}{it.summary}{:else if it.state === "active"}<span class="muted"
                        >Working, or waiting for your answer in the thread.</span
                      >{:else}<span class="muted">—</span>{/if}
                  </td>
                  <td class="small" title={it.created_at}>{dateTime(it.created_at)}</td>
                  <td class="small">{duration(it.created_at, it.finished_at ?? it.reported_at)}</td>
                  <td class="small">
                    {#if it.thread_url}
                      <a href={it.thread_url} target="_blank" rel="noreferrer">Open ↗</a>
                    {:else if it.thread_id}
                      <button
                        class="btn ghost small mono"
                        title="Copy thread id {it.thread_id}"
                        onclick={() => navigator.clipboard?.writeText(it.thread_id!)}>{it.thread_id.slice(0, 8)}</button
                      >
                    {:else}—{/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    {:else if tab === "plan"}
      {#if layout?.status === "invalid"}
        <div class="alert warn">
          <strong>The .t3loop/ plan has problems:</strong>
          <ul>
            {#each layout.problems as p, i (i)}<li>{p}</li>{/each}
          </ul>
        </div>
      {:else if layout?.status === "unavailable"}
        <div class="alert info">
          t3loop can't see the project folder (<span class="mono">{layout.path}</span>). Mount the workspace into the
          t3loop container (and set <code>path_map</code> if the path differs) to show the plan here.
        </div>
      {:else if progress}
        <div class="stack">
          {#each progress.milestones.map((m) => ({ m, tasks: milestoneTasks(m.id) })) as { m, tasks } (m.id)}
            <div class="card">
              <div class="card-header spread">
                <div class="row">
                  <span class="muted mono">{m.id}</span>
                  <h2>{m.title}</h2>
                </div>
                <div class="row">
                  {#if m.status}<span
                      class="pill {m.status === 'done' ? 'green' : m.status === 'active' ? 'blue' : 'gray'}"
                      >{m.status}</span
                    >{/if}
                  <span class="muted small">{tasks.filter((t) => t.status === "done").length}/{tasks.length}</span>
                </div>
              </div>
              {#if tasks.length > 0}
                <ul class="tasks">
                  {#each tasks as t (t.id)}
                    <li class={t.status}>
                      <span class="icon">{taskIcon[t.status]}</span>
                      <span class="muted mono">{t.id}</span>
                      <span>{t.title}</span>
                    </li>
                  {/each}
                </ul>
              {/if}
            </div>
          {/each}
          {#if orphanTasks.length > 0}
            <div class="card">
              <div class="card-header"><h2>Other tasks</h2></div>
              <ul class="tasks">
                {#each orphanTasks as t (t.id)}
                  <li class={t.status}>
                    <span class="icon">{taskIcon[t.status]}</span>
                    <span class="muted mono">{t.id}</span>
                    <span>{t.title}</span>
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
        </div>
      {/if}
    {:else if tab === "settings" && form}
      <div class="stack">
        <div class="card">
          <div class="card-header"><h2>General</h2></div>
          <div class="card-body stack">
            <label class="field">
              <span>Name</span>
              <input type="text" bind:value={form.name} />
            </label>
            <label class="field">
              <span>Brief</span>
              <textarea rows="4" bind:value={form.brief}></textarea>
              <span class="hint">Only used by the setup agent. Iterations read the plan in .t3loop/.</span>
            </label>
          </div>
        </div>
        <div class="card">
          <div class="card-header"><h2>Guardrails</h2></div>
          <div class="card-body"><GuardrailsEditor bind:value={form.guardrails} /></div>
        </div>
        <div class="card">
          <div class="card-header"><h2>Agent threads</h2></div>
          <div class="card-body"><ThreadOptionsEditor bind:value={form.thread_options} /></div>
        </div>
        <div class="spread">
          <button class="btn danger" disabled={busy} onclick={remove}>Delete loop</button>
          <div class="row">
            {#if saved}<span class="small" style="color:var(--green)">✓ {saved}</span>{/if}
            <button class="btn primary" disabled={busy || !form.name.trim()} onclick={saveSettings}>
              Save changes
            </button>
          </div>
        </div>
        <p class="muted small">
          Created {relative(l.created_at)} · Loop id <span class="mono">{l.id}</span> · Project id
          <span class="mono">{l.project_id}</span>
        </p>
      </div>
    {/if}
  </div>
{/if}

<style>
  .header {
    margin-top: 0.35rem;
    align-items: flex-start;
  }
  .actions {
    flex-shrink: 0;
  }
  .stats {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 0.75rem;
  }
  .stat {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    padding: 0.8rem 1rem;
  }
  .stat strong {
    font-size: 1.15rem;
  }
  .stat strong.small {
    font-size: 0.9rem;
  }
  @media (max-width: 800px) {
    .stats {
      grid-template-columns: repeat(2, 1fr);
    }
  }
  .tabs {
    display: flex;
    gap: 0.25rem;
    border-bottom: 1px solid var(--border);
  }
  .tabs button {
    padding: 0.55rem 0.9rem;
    border: none;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--muted);
    font: inherit;
    font-weight: 500;
    cursor: pointer;
    margin-bottom: -1px;
  }
  .tabs button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .tasks {
    list-style: none;
    margin: 0;
    padding: 0.4rem 0;
  }
  .tasks li {
    display: flex;
    gap: 0.6rem;
    padding: 0.35rem 1.25rem;
  }
  .tasks .icon {
    width: 1rem;
    text-align: center;
  }
  .tasks li.done {
    color: var(--muted);
  }
  .tasks li.done .icon {
    color: var(--green);
  }
  .tasks li.in_progress .icon {
    color: var(--blue);
  }
  .tasks li.blocked .icon {
    color: var(--red);
  }
  td .btn.small {
    padding: 0 0.3rem;
    height: auto;
  }
</style>
