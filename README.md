# t3loop

A sidecar for [t3code](https://t3.codes) that runs **guardrailed agent loops**.

t3loop does not do the work, plan it, or decide what runs in parallel. Its only
jobs are to keep exactly one agent thread per loop running at a time, start the
next one when the current one is finished, and stop the loop when a guardrail
trips. All planning state lives in the project repository under `.t3loop/`, so
any iteration can start with a clean context and rebuild it from the files.
To avoid paying for that rebuild every time, consecutive iterations share a thread
while it is still small (see [Thread reuse](#thread-reuse)).

## How a loop runs

```
create loop ──▶ setup thread ──(user settles it)──▶ validate .t3loop/ ──▶ iteration #1 ──▶ #2 ──▶ … ──▶ complete
                     ▲                                    │ invalid                    │
                     └──── unsettle + list problems ◀─────┘          guardrail tripped └──▶ halted
```

1. **Setup.** t3loop starts a setup thread in the project. The setup agent works
   with the user on goals, milestones, tasks and the *working model* (root checkout
   vs. worktrees, commit/PR policy, checks, when to parallelise) and writes them
   into `.t3loop/` in a fixed layout.
2. **Ready.** When the user settles the setup thread, t3loop validates the layout.
   If it's invalid, t3loop unsettles the thread and posts the problems back to the
   setup agent.
3. **Iterate.** t3loop starts a fresh thread whose prompt points at `.t3loop/` and
   includes a one-time report callback. The agent picks work, may spawn subagents,
   updates the files, and as its last step does:

   ```sh
   curl -X POST "$REPORT_URL" -H "Authorization: Bearer $TOKEN" \
        -H 'Content-Type: application/json' \
        -d '{"outcome":"continue","summary":"…","fresh_thread":false}'
   ```

   `outcome` is `continue`, `complete` (the loop stops) or `failed`. `fresh_thread`
   (optional) asks for the next iteration to start in a new thread.
4. **Settle or continue.** Once the agent's turn has ended, t3loop either sends the
   next iteration into the same thread (with a new report token) or settles the
   thread and starts the next iteration in a fresh one.

**Questions block the loop by design.** An agent that needs the user asks in chat.
The thread stays unsettled, so no new iteration starts. When the user answers, the
agent continues and reports. A thread that goes idle without reporting just stays
visible and unsettled in t3code. If the user settles an iteration thread
themselves, t3loop counts it as `manually_settled` and moves on.

## The `.t3loop/` layout

Fixed across all workspaces (templates in [`templates/layout`](templates/layout)):

| File               | Content                                                     |
| ------------------ | ----------------------------------------------------------- |
| `README.md`        | The protocol and formats (verbatim copy of the template)    |
| `goal.md`          | Objective, scope, non-goals, definition of done             |
| `working-model.md` | Workspace/branch model, commits/PRs, verification, escalation |
| `milestones.md`    | `## M1: Title` + `Status:` + exit criteria                  |
| `tasks.md`         | `- [ ] T-001 Title` lines under milestone headings (`[ ]` `[~]` `[x]` `[!]`) |
| `decisions.md`     | `## D-001: Title` decision records                          |
| `journal.md`       | One `## Iteration N` entry per iteration                    |

`t3loop validate <project>` checks a layout locally and prints the parsed progress.

## Dashboard

t3loop serves a web UI at its root URL (e.g. `http://localhost:7373`):

- **Loops:** state, plan progress, the latest iteration, and why a loop is waiting or halted.
- **New loop:** pick a t3code project, write the brief, set guardrails (including
  time windows) and the runtime mode/model for agent threads.
- **Loop page:** pause/resume/stop, the iteration history with summaries, the parsed
  `.t3loop/` plan (milestones and tasks), and editable settings.

If `api_token` is set, the UI asks for it once and keeps it in the browser.
Thread links need `t3.thread_url` (e.g. `"{base}/{thread_id}"`, matching how your
t3code instance addresses threads); without it the UI shows copyable thread ids.

The UI is a Svelte 5 + Vite app in [`web/`](web), built into `web/dist` and embedded
into the binary at compile time:

```sh
cd web && npm ci && npm run build && cd .. && cargo build --release
```

For UI development, run `cargo run -- serve` and `cd web && npm run dev`; Vite proxies
API calls to `http://127.0.0.1:7373` (override with `T3LOOP_URL`).

## Thread reuse

Every model call re-sends the thread's whole context, and a fresh thread first
spends tens of thousands of tokens re-reading `.t3loop/` and the code it needs.
So after a `continue` report t3loop keeps the thread open and starts the next
iteration in it with a short continuation prompt, unless:

- the agent reported `"fresh_thread": true` (its next task needs different code,
  or it judges its context large);
- the thread already ran `max_iterations_per_thread` iterations (default 3);
- the thread has `max_thread_items` timeline items or more (default 45). Item
  count is the only size signal t3code exposes; one item is roughly one tool call
  or message, about 2k tokens of context on average;
- the next iteration cannot start right away (halt, pause, stop, schedule
  window, cooldown or throttle). A kept thread is then settled.

Set `max_iterations_per_thread` to `1` for the old behaviour (fresh thread per
iteration). The layout README also tells agents how to keep their context small:
read only the planning files they need, use `grep` and line ranges, hand broad
searches to subagents, and archive old journal entries.

## Guardrails

Set per loop on creation or later with `PUT /v1/loops/{id}/guardrails`:

| Field                             | Default | Effect                                                        |
| --------------------------------- | ------- | ------------------------------------------------------------- |
| `max_iterations`                  | none    | Halt after N iterations                                       |
| `max_consecutive_failures`        | `3`     | Halt after N `failed`/`abandoned` iterations in a row         |
| `deadline`                        | none    | Halt once this RFC 3339 instant has passed                    |
| `cooldown_secs`                   | `0`     | Wait this long between iterations                             |
| `max_iterations_per_day`          | none    | Throttle: wait (don't halt) once N started in the last 24h    |
| `manual_settle_counts_as_failure` | `false` | Count user-settled threads without a report as failures       |
| `schedule`                        | none    | Only start iterations inside local-time windows (see below)   |
| `max_iterations_per_thread`       | `3`     | Start a fresh thread after N iterations in one thread         |
| `max_thread_items`                | `45`    | Start a fresh thread once the thread has N timeline items     |

### Time windows

Run a loop only at night, for example to use a subscription while you're not using it:

```json
"guardrails": {
  "schedule": {
    "timezone": "Europe/Berlin",
    "windows": [{ "start": "01:00", "end": "08:00" }],
    "min_remaining_mins": 45
  }
}
```

- Times are local to `timezone` (IANA name, default `UTC`). DST is handled.
- `end` earlier than `start` crosses midnight (`22:00`–`06:00`).
- Optional `days: ["mon", …]` limits the days a window *starts* on.
- Several windows can be given; an iteration may start while any is open.
- The schedule gates **starts only**. An iteration that is still running when the
  window closes is not interrupted. `min_remaining_mins` skips starting a new one
  when the window closes soon.
- The setup thread is not gated, since you're working in it interactively.
- While waiting, `GET /v1/loops/{id}` shows the next opening time in `state_reason`.

`POST /v1/loops/{id}/resume` restarts a halted or paused loop and resets the failure streak.

## API

| Method & path                        | Purpose                                              |
| ------------------------------------ | ---------------------------------------------------- |
| `GET /healthz`                       | Liveness and whether a t3code credential is present  |
| `POST /v1/report`                    | Agent callback (bearer = per-iteration token)        |
| `GET /v1/loops`                      | List loops                                           |
| `POST /v1/loops`                     | Create a loop (see below)                            |
| `GET /v1/info`                       | Settings the dashboard needs                         |
| `GET /v1/projects`                   | t3code projects (for the new-loop form)              |
| `GET /v1/loops/{id}`                 | Loop, iterations, and live `.t3loop/` progress       |
| `PATCH /v1/loops/{id}`               | Change `name`, `brief`, `thread_options`             |
| `DELETE /v1/loops/{id}`              | Forget a loop (threads in t3code are untouched)      |
| `POST /v1/loops/{id}/pause\|resume\|stop` | Control                                         |
| `PUT /v1/loops/{id}/guardrails`      | Replace guardrails                                   |
| `GET /oauth/start`                   | Connect t3loop to t3code (browser)                   |

`/v1/loops*` requires `Authorization: Bearer <api_token>` when `api_token` is set.

```sh
curl -X POST http://localhost:7373/v1/loops -H 'Content-Type: application/json' -d '{
  "name": "payments-refactor",
  "project_id": "<t3code project id>",
  "brief": "Move payment handling behind a provider interface and add Stripe.",
  "guardrails": { "max_iterations": 30, "cooldown_secs": 60 },
  "thread_options": { "runtime_mode": "full-access" }
}'
```

`"skip_setup": true` starts iterating right away if `.t3loop/` already exists.
`thread_options` also accepts `model_selection` (passed through to t3code) and
`setup_model_selection` / `setup_runtime_mode` for the setup thread only.

## Talking to t3code

t3loop uses t3code's MCP endpoint (`/mcp`, Streamable HTTP) with the same
orchestration tools agents use: `t3_project_read`, `t3_thread_launch`,
`t3_thread_read`, `t3_thread_organize` (settle/unsettle) and `t3_thread_send`.
Thread launches use idempotent `clientRequestId`s, so a crash mid-launch never
creates duplicate threads.

**Credential.** Either set `T3LOOP_T3_TOKEN`, or open `<t3loop>/oauth/start` in a
browser once. That runs t3code's OAuth flow (dynamic client registration +
PKCE, scopes `orchestration:read orchestration:operate`) and stores the token in
the database.

## Running as a sidecar

```yaml
services:
  t3code:
    # …your existing t3code service, reachable as http://t3code:3773
  t3loop:
    build: ./t3-loop
    environment:
      T3LOOP_PUBLIC_URL: http://t3loop:7373      # what agents inside t3code call
      T3LOOP_BROWSER_URL: http://localhost:7373  # what your browser calls (OAuth)
      T3LOOP_T3_URL: http://t3code:3773
      T3LOOP_T3_BROWSER_URL: http://localhost:3773
      T3LOOP_API_TOKEN: change-me
    volumes:
      - t3loop-data:/data
      - workspace:/workspace:ro   # optional: enables layout validation + progress
    ports: ["7373:7373"]
```

All settings can also come from a TOML file (`--config`, see
[`t3loop.example.toml`](t3loop.example.toml)). Env vars override the file.

## Development

```sh
cargo test                         # engine, API, layout, schedule and MCP parsing tests (t3code is faked)
cd web && npm run check            # Svelte/TypeScript checks
cargo run -- serve
```
