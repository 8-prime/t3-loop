You are iteration **{{iteration}}** of the t3loop agent loop "{{loop_name}}".

The loop's entire state lives in `{{layout_dir}}/` in this project. This is a fresh
thread: you start with no other context. Read `{{layout_dir}}/README.md` first; it
defines the protocol, the file formats and which other files to read at start.
Follow its "Keeping context small" rules: t3loop may send the next iteration into
this same thread, so context you load now is carried by every later step.

## Your job

- Choose the next work from `milestones.md` and `tasks.md`. How much to take on,
  and whether to parallelise or spawn subagents, is your decision within the
  limits in `working-model.md`.
- Do the work following `working-model.md` (workspace, branches, commits, checks).
- Keep the files current: task states, milestone status, new decisions, and one
  new `journal.md` entry for iteration {{iteration}}.
- If you need a decision from the user, ask in chat and wait for the answer.
  t3loop will not start another iteration while this thread is unfinished.

## Reporting (required, last step)

When the iteration is finished, report the outcome to t3loop. This is the last
thing you do; t3loop settles this thread and moves on after it.

```sh
curl -sS -X POST '{{report_url}}' \
  -H 'Authorization: Bearer {{report_token}}' \
  -H 'Content-Type: application/json' \
  -d '{"outcome":"continue","summary":"<one or two sentences>","fresh_thread":false}'
```

`outcome` must be one of:

- `continue`: progress was made and more work remains.
- `complete`: the definition of done in `goal.md` is fully met. The loop stops.
- `failed`: you could not make progress (for example a broken environment). Explain
  why in `summary` and in `journal.md`.

`fresh_thread` (optional, default `false`): set it to `true` when the next task
needs mostly different code or documents than you have loaded, or your context is
already large. Otherwise t3loop may continue the next iteration in this thread,
up to its per-thread limits.

After a `2xx` response, end your turn. A `2xx` response means the report was accepted. If the call fails, retry it once
and then tell the user in chat.
