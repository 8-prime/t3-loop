<script lang="ts">
  import type { Day, Guardrails } from "../lib/types";
  import { defaultSchedule } from "../lib/guardrails";

  let { value = $bindable() }: { value: Guardrails } = $props();

  const days: { id: Day; label: string }[] = [
    { id: "mon", label: "Mo" },
    { id: "tue", label: "Tu" },
    { id: "wed", label: "We" },
    { id: "thu", label: "Th" },
    { id: "fri", label: "Fr" },
    { id: "sat", label: "Sa" },
    { id: "sun", label: "Su" },
  ];
  const timezones: string[] = (Intl as any).supportedValuesOf?.("timeZone") ?? [];

  // datetime-local works in local time without zone; the API wants RFC 3339.
  function toLocalInput(iso: string | null): string {
    if (!iso) return "";
    const d = new Date(iso);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function setDeadline(v: string) {
    value.deadline = v ? new Date(v).toISOString() : null;
  }

  function toggleSchedule(on: boolean) {
    value.schedule = on ? defaultSchedule() : null;
  }

  function toggleDay(i: number, d: Day) {
    const w = value.schedule!.windows[i];
    const current = w.days && w.days.length > 0 ? w.days : days.map((x) => x.id);
    const next = current.includes(d) ? current.filter((x) => x !== d) : [...current, d];
    w.days = days.map((x) => x.id).filter((x) => next.includes(x));
  }

  const dayActive = (i: number, d: Day) => {
    const w = value.schedule!.windows[i];
    return !w.days || w.days.length === 0 || w.days.includes(d);
  };

  const crossesMidnight = (start: string, end: string) => !!start && !!end && end <= start;
</script>

<div class="stack">
  <section class="stack">
    <div>
      <h3>Limits</h3>
      <p class="hint">The loop halts when one of these trips. Resuming resets the failure streak.</p>
    </div>
    <div class="form-grid">
      <label class="field">
        <span>Max iterations</span>
        <input type="number" min="1" placeholder="No limit" bind:value={value.max_iterations} />
      </label>
      <label class="field">
        <span>Max consecutive failures</span>
        <input type="number" min="1" placeholder="No limit" bind:value={value.max_consecutive_failures} />
      </label>
      <label class="field">
        <span>Deadline</span>
        <input
          type="datetime-local"
          value={toLocalInput(value.deadline)}
          onchange={(e) => setDeadline(e.currentTarget.value)}
        />
      </label>
    </div>
  </section>

  <section class="stack">
    <div>
      <h3>Pacing</h3>
      <p class="hint">These wait instead of halting.</p>
    </div>
    <div class="form-grid">
      <label class="field">
        <span>Cooldown between iterations</span>
        <div class="row">
          <input
            type="number"
            min="0"
            value={Math.round((value.cooldown_secs ?? 0) / 60)}
            oninput={(e) => (value.cooldown_secs = Math.max(0, Number(e.currentTarget.value) || 0) * 60)}
          />
          <span class="muted">min</span>
        </div>
      </label>
      <label class="field">
        <span>Max iterations per 24 h</span>
        <input type="number" min="1" placeholder="No limit" bind:value={value.max_iterations_per_day} />
      </label>
    </div>
    <label class="checkbox">
      <input type="checkbox" bind:checked={value.manual_settle_counts_as_failure} />
      <span>
        Count threads I settle myself (without a report) as failures
        <span class="hint" style="display:block">Otherwise they count as "continue".</span>
      </span>
    </label>
  </section>

  <section class="stack">
    <div>
      <h3>Thread reuse</h3>
      <p class="hint">
        An iteration that reports "continue" hands its thread to the next one, so the loaded context is not
        rebuilt. A fresh thread starts once either limit is reached or the agent asks for one. Set iterations
        per thread to 1 for a fresh thread every time.
      </p>
    </div>
    <div class="form-grid">
      <label class="field">
        <span>Iterations per thread</span>
        <input type="number" min="1" placeholder="No limit" bind:value={value.max_iterations_per_thread} />
      </label>
      <label class="field">
        <span>Max thread items before a fresh thread</span>
        <input type="number" min="1" placeholder="No limit" bind:value={value.max_thread_items} />
      </label>
    </div>
  </section>

  <section class="stack">
    <label class="checkbox">
      <input type="checkbox" checked={!!value.schedule} onchange={(e) => toggleSchedule(e.currentTarget.checked)} />
      <span>
        <strong>Only start iterations during time windows</strong>
        <span class="hint" style="display:block">
          For example at night, to use your subscription while you're not using it. A running iteration is never
          interrupted when a window closes.
        </span>
      </span>
    </label>

    {#if value.schedule}
      <div class="schedule stack">
        <div class="form-grid">
          <label class="field">
            <span>Time zone</span>
            <input type="text" list="t3loop-timezones" bind:value={value.schedule.timezone} />
            <datalist id="t3loop-timezones">
              {#each timezones as tz (tz)}
                <option value={tz}></option>
              {/each}
            </datalist>
          </label>
          <label class="field">
            <span>Don't start if the window closes within</span>
            <div class="row">
              <input type="number" min="0" bind:value={value.schedule.min_remaining_mins} />
              <span class="muted">min</span>
            </div>
          </label>
        </div>

        {#each value.schedule.windows as w, i (i)}
          <div class="window">
            <div class="row">
              <input type="time" bind:value={w.start} aria-label="Start" />
              <span class="muted">to</span>
              <input type="time" bind:value={w.end} aria-label="End" />
              {#if crossesMidnight(w.start, w.end)}
                <span class="pill gray">overnight</span>
              {/if}
            </div>
            <div class="row days">
              {#each days as d (d.id)}
                <button
                  type="button"
                  class={["day", { on: dayActive(i, d.id) }]}
                  onclick={() => toggleDay(i, d.id)}
                  title="Window starts on this day">{d.label}</button
                >
              {/each}
            </div>
            <button
              type="button"
              class="btn ghost small danger"
              disabled={value.schedule.windows.length === 1}
              onclick={() => value.schedule!.windows.splice(i, 1)}>Remove</button
            >
          </div>
        {/each}
        <div>
          <button
            type="button"
            class="btn small"
            onclick={() => value.schedule!.windows.push({ start: "01:00", end: "08:00" })}>+ Add window</button
          >
        </div>
      </div>
    {/if}
  </section>
</div>

<style>
  section + section {
    border-top: 1px solid var(--border);
    padding-top: 1rem;
  }
  .schedule {
    padding: 1rem;
    border-radius: var(--radius);
    background: var(--surface-2);
  }
  .window {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.75rem 1.25rem;
  }
  .window input[type="time"] {
    width: 8rem;
  }
  .days {
    gap: 0.25rem;
  }
  .day {
    width: 2rem;
    height: 2rem;
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--surface);
    color: var(--muted);
    font: inherit;
    font-size: 0.78rem;
    cursor: pointer;
  }
  .day.on {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-text);
  }
</style>
