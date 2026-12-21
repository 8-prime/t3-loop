<script lang="ts">
  import { api } from "../lib/api.svelte";
  import { poll } from "../lib/poll.svelte";
  import { relative, scheduleLabel, outcomeLabel } from "../lib/format";
  import StateBadge from "../components/StateBadge.svelte";
  import ProgressBar from "../components/ProgressBar.svelte";

  const loops = poll(() => api.loops());
</script>

<div class="stack">
  <div class="spread">
    <div>
      <h1>Loops</h1>
      <p class="muted">Each loop runs one agent thread at a time in its t3code project.</p>
    </div>
    <a class="btn primary" href="#/new">+ New loop</a>
  </div>

  {#if loops.error}
    <div class="alert error">{loops.error}</div>
  {/if}

  {#if loops.data && loops.data.length === 0}
    <div class="card empty">
      <h2>No loops yet</h2>
      <p>Create a loop for a t3code project. A setup agent will plan the work with you first.</p>
      <a class="btn primary" href="#/new">Create your first loop</a>
    </div>
  {:else if loops.data}
    <div class="list">
      {#each loops.data.map((s) => ({ s, l: s.loop, sched: scheduleLabel(s.loop.guardrails) })) as { s, l, sched } (l.id)}
        <a class="card item" href="#/loops/{l.id}">
          <div class="main">
            <div class="row">
              <h2>{l.name}</h2>
              <StateBadge state={l.state} />
              {#if sched}<span class="pill gray" title="Only starts iterations in these windows">☾ {sched}</span>{/if}
            </div>
            <div class="muted small mono">{l.workspace_root}</div>
            {#if l.last_error}
              <div class="small" style="color:var(--red)">⚠ {l.last_error}</div>
            {:else if l.state_reason}
              <div class="small muted">{l.state_reason}</div>
            {/if}
          </div>
          <div class="side">
            {#if s.progress}
              <ProgressBar {...s.progress} />
            {:else}
              <span class="muted small">No plan yet</span>
            {/if}
            <div class="muted small">
              {s.iteration_count} iteration{s.iteration_count === 1 ? "" : "s"}
              {#if s.latest_iteration}
                · #{s.latest_iteration.number}
                {s.latest_iteration.outcome
                  ? outcomeLabel[s.latest_iteration.outcome].toLowerCase()
                  : s.latest_iteration.state}
                {relative(s.latest_iteration.finished_at ?? s.latest_iteration.created_at)}
              {/if}
            </div>
          </div>
        </a>
      {/each}
    </div>
  {:else if loops.loading}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .list {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }
  .item {
    display: grid;
    grid-template-columns: 1fr 260px;
    gap: 1.5rem;
    padding: 1rem 1.25rem;
    color: inherit;
  }
  .item:hover {
    text-decoration: none;
    border-color: var(--accent);
  }
  .main {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
    min-width: 0;
  }
  .main .row {
    flex-wrap: wrap;
  }
  .side {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 0.35rem;
  }
  @media (max-width: 700px) {
    .item {
      grid-template-columns: 1fr;
      gap: 0.75rem;
    }
  }
</style>
