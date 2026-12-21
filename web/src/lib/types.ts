export type LoopState = "setting_up" | "running" | "paused" | "completed" | "halted";
export type IterationState = "launching" | "active" | "reported" | "finished";
export type Outcome = "continue" | "complete" | "failed" | "manually_settled" | "abandoned";
export type Day = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";

export interface Window {
  start: string;
  end: string;
  days?: Day[];
}

export interface Schedule {
  timezone: string;
  windows: Window[];
  min_remaining_mins: number;
}

export interface Guardrails {
  max_iterations: number | null;
  max_consecutive_failures: number | null;
  deadline: string | null;
  cooldown_secs: number;
  max_iterations_per_day: number | null;
  manual_settle_counts_as_failure: boolean;
  schedule: Schedule | null;
  max_iterations_per_thread: number | null;
  max_thread_items: number | null;
}

export interface ThreadOptions {
  model_selection: Record<string, unknown> | null;
  runtime_mode: string | null;
  setup_model_selection: Record<string, unknown> | null;
  setup_runtime_mode: string | null;
}

export interface Loop {
  id: string;
  name: string;
  project_id: string;
  brief: string;
  workspace_root: string;
  state: LoopState;
  state_reason: string | null;
  setup_thread_id: string | null;
  setup_thread_url: string | null;
  guardrails: Guardrails;
  thread_options: ThreadOptions;
  consecutive_failures: number;
  last_error: string | null;
  created_at: string;
  updated_at: string;
  started_at: string | null;
}

export interface Iteration {
  id: string;
  loop_id: string;
  number: number;
  thread_id: string | null;
  thread_url: string | null;
  state: IterationState;
  outcome: Outcome | null;
  summary: string | null;
  fresh_thread: boolean;
  thread_decision: string | null;
  created_at: string;
  reported_at: string | null;
  finished_at: string | null;
}

export interface ProgressSummary {
  open: number;
  in_progress: number;
  done: number;
  blocked: number;
  total: number;
}

export interface LoopSummary {
  loop: Loop;
  iteration_count: number;
  latest_iteration: Iteration | null;
  progress: ProgressSummary | null;
}

export type TaskStatus = "open" | "in_progress" | "done" | "blocked";

export interface Task {
  id: string;
  title: string;
  status: TaskStatus;
  milestone: string | null;
}

export interface Milestone {
  id: string;
  title: string;
  status: string | null;
}

export interface Progress {
  milestones: Milestone[];
  tasks: Task[];
  open: number;
  in_progress: number;
  done: number;
  blocked: number;
}

export type Layout =
  | { status: "valid"; progress: Progress }
  | { status: "invalid"; problems: string[] }
  | { status: "unavailable"; path: string };

export interface LoopDetail {
  loop: Loop;
  iterations: Iteration[];
  layout: Layout;
}

export interface Project {
  id: string;
  title: string;
  workspace_root: string;
}

export interface Info {
  version: string;
  t3_url: string;
  t3_credential: boolean;
  oauth_start: string;
  report_url: string;
  layout_dir: string;
  thread_links: boolean;
  poll_interval_secs: number;
}

export const defaultGuardrails = (): Guardrails => ({
  max_iterations: null,
  max_consecutive_failures: 3,
  deadline: null,
  cooldown_secs: 0,
  max_iterations_per_day: null,
  manual_settle_counts_as_failure: false,
  schedule: null,
  max_iterations_per_thread: 3,
  max_thread_items: 45,
});
