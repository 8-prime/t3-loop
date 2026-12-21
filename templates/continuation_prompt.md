You are iteration **{{iteration}}** of the t3loop agent loop "{{loop_name}}",
continuing in this thread. The previous iteration's report was accepted.

You already have the protocol and the project context loaded. Do not re-read
`{{layout_dir}}/` in full: re-read `{{layout_dir}}/tasks.md` (the previous
iteration updated it) and anything else only if you need it. Files may have
changed outside this thread only through the previous iteration's own work.

## Your job

Same as before: choose the next work from `milestones.md` and `tasks.md`, do it
following `working-model.md`, keep the files current, and write one new
`journal.md` entry for iteration {{iteration}}. If you need a decision from the
user, ask in chat and wait.

## Reporting (required, last step)

This iteration has a **new** report token; the previous one no longer works.

```sh
curl -sS -X POST '{{report_url}}' \
  -H 'Authorization: Bearer {{report_token}}' \
  -H 'Content-Type: application/json' \
  -d '{"outcome":"continue","summary":"<one or two sentences>","fresh_thread":false}'
```

`outcome` is `continue`, `complete` (definition of done in `goal.md` fully met) or
`failed` (no progress possible; explain in `summary` and `journal.md`).

Set `"fresh_thread": true` when the next task needs mostly different code or
documents than you have loaded, or this thread's context has grown large.
t3loop also starts a fresh thread on its own once this one reaches its
per-thread limits.

After a `2xx` response, end your turn. If the call fails, retry it once and then
tell the user in chat.
