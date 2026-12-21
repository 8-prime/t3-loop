import type { Guardrails, Info, LoopDetail, LoopSummary, Loop, Project, ThreadOptions } from "./types";

const TOKEN_KEY = "t3loop.apiToken";

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

/** Shared auth state: the UI shows a token prompt while `needsToken` is true. */
export const auth = $state({ needsToken: false });

export function setToken(token: string) {
  localStorage.setItem(TOKEN_KEY, token.trim());
  auth.needsToken = false;
}

export function clearToken() {
  localStorage.removeItem(TOKEN_KEY);
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  const token = localStorage.getItem(TOKEN_KEY);
  if (token) headers["Authorization"] = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";

  const res = await fetch(path, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (res.status === 401) auth.needsToken = true;
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  let data: any = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = { error: text };
  }
  if (!res.ok) throw new ApiError(res.status, data?.error ?? `${res.status} ${res.statusText}`);
  return data as T;
}

export const api = {
  info: () => request<Info>("GET", "/v1/info"),
  projects: () => request<{ projects: Project[] }>("GET", "/v1/projects").then((r) => r.projects),
  loops: () => request<{ loops: LoopSummary[] }>("GET", "/v1/loops").then((r) => r.loops),
  loop: (id: string) => request<LoopDetail>("GET", `/v1/loops/${id}`),
  create: (body: {
    name: string;
    project_id: string;
    brief: string;
    guardrails: Guardrails;
    thread_options: ThreadOptions;
    skip_setup: boolean;
  }) => request<{ loop: Loop }>("POST", "/v1/loops", body).then((r) => r.loop),
  patch: (id: string, body: { name?: string; brief?: string; thread_options?: ThreadOptions }) =>
    request<{ loop: Loop }>("PATCH", `/v1/loops/${id}`, body).then((r) => r.loop),
  guardrails: (id: string, g: Guardrails) =>
    request<{ loop: Loop }>("PUT", `/v1/loops/${id}/guardrails`, g).then((r) => r.loop),
  action: (id: string, action: "pause" | "resume" | "stop") =>
    request<{ loop: Loop }>("POST", `/v1/loops/${id}/${action}`).then((r) => r.loop),
  remove: (id: string) => request<void>("DELETE", `/v1/loops/${id}`),
};
