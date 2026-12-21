import type { Guardrails, Schedule, ThreadOptions } from "./types";

const num = (v: unknown): number | null => {
  if (v === null || v === undefined || v === "") return null;
  const n = Number(v);
  return Number.isFinite(n) && n >= 0 ? Math.floor(n) : null;
};

/** Clean form state into what the API expects (empty inputs → null). */
export function normalizeGuardrails(g: Guardrails): Guardrails {
  return {
    max_iterations: num(g.max_iterations),
    max_consecutive_failures: num(g.max_consecutive_failures),
    deadline: g.deadline || null,
    cooldown_secs: num(g.cooldown_secs) ?? 0,
    max_iterations_per_day: num(g.max_iterations_per_day),
    manual_settle_counts_as_failure: !!g.manual_settle_counts_as_failure,
    max_iterations_per_thread: num(g.max_iterations_per_thread),
    max_thread_items: num(g.max_thread_items),
    schedule: g.schedule
      ? {
          timezone: g.schedule.timezone.trim() || "UTC",
          min_remaining_mins: num(g.schedule.min_remaining_mins) ?? 0,
          windows: g.schedule.windows.map((w) => ({
            start: w.start,
            end: w.end,
            ...(w.days && w.days.length > 0 && w.days.length < 7 ? { days: w.days } : {}),
          })),
        }
      : null,
  };
}

export function defaultSchedule(): Schedule {
  return {
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
    windows: [{ start: "01:00", end: "08:00" }],
    min_remaining_mins: 30,
  };
}

export function emptyThreadOptions(): ThreadOptions {
  return {
    model_selection: null,
    runtime_mode: null,
    setup_model_selection: null,
    setup_runtime_mode: null,
  };
}

export const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));
