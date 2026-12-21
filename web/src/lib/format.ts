import type { Guardrails, LoopState, Outcome } from "./types";

export function relative(iso: string | null | undefined): string {
  if (!iso) return "—";
  const diff = (Date.now() - new Date(iso).getTime()) / 1000;
  const abs = Math.abs(diff);
  const fmt = (n: number, unit: string) => `${Math.round(n)} ${unit}${Math.round(n) === 1 ? "" : "s"}`;
  const s =
    abs < 60 ? "just now"
    : abs < 3600 ? fmt(abs / 60, "min")
    : abs < 86400 ? fmt(abs / 3600, "hour")
    : fmt(abs / 86400, "day");
  if (s === "just now") return s;
  return diff >= 0 ? `${s} ago` : `in ${s}`;
}

export function dateTime(iso: string | null | undefined): string {
  if (!iso) return "—";
  return new Date(iso).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function duration(from: string | null, to: string | null): string {
  if (!from) return "—";
  const ms = (to ? new Date(to).getTime() : Date.now()) - new Date(from).getTime();
  const min = Math.round(ms / 60000);
  if (min < 60) return `${min} min`;
  const h = Math.floor(min / 60);
  return `${h} h ${min % 60} min`;
}

export const stateLabel: Record<LoopState, string> = {
  setting_up: "Setting up",
  running: "Running",
  paused: "Paused",
  completed: "Completed",
  halted: "Halted",
};

export const outcomeLabel: Record<Outcome, string> = {
  continue: "Continue",
  complete: "Complete",
  failed: "Failed",
  manually_settled: "Settled by you",
  abandoned: "Abandoned",
};

export function scheduleLabel(g: Guardrails): string | null {
  const s = g.schedule;
  if (!s || s.windows.length === 0) return null;
  const windows = s.windows.map((w) => `${w.start}–${w.end}`).join(", ");
  return `${windows} ${s.timezone}`;
}
