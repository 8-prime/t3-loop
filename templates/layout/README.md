# .t3loop

This directory is the persistent memory of a **t3loop** agent loop. t3loop starts
one fresh agent thread per iteration; every iteration rebuilds its context from
these files, does a slice of work, writes its results back here, and reports to
t3loop. Nothing else carries over between iterations, so the state must live here.

The layout is fixed and shared by every workspace that t3loop drives. Do not
rename files or change the heading and line formats described below; t3loop
parses them.

| File               | Purpose                                                        | Who edits                    |
| ------------------ | -------------------------------------------------------------- | ---------------------------- |
| `README.md`        | This file. The fixed protocol.                                 | nobody                       |
| `goal.md`          | Objective, scope, non-goals, definition of done.               | setup; user                  |
| `working-model.md` | How work is carried out: workspace/branch model, commits, PRs, verification. | setup; user  |
| `milestones.md`    | Ordered milestones with exit criteria.                         | setup; iterations (status)   |
| `tasks.md`         | The task backlog, one checkbox line per task.                  | setup; iterations            |
| `decisions.md`     | Decision log. Append, never rewrite history.                   | setup; iterations            |
| `journal.md`       | Append-only log, one entry per iteration.                      | iterations                   |

## Formats

### milestones.md

```
## M1: <title>
Status: planned | active | done
Exit criteria:
- <observable criterion>
```

### tasks.md

One task per line, grouped under milestone headings:

```
## M1: <title>
- [ ] T-001 <imperative title>
- [~] T-002 <title> (in progress)
- [x] T-003 <title>
- [!] T-004 <title> (blocked: <reason>)
```

`[ ]` open, `[~]` in progress, `[x]` done, `[!]` blocked. IDs are never reused.
Indented lines under a task are free-form notes.

### decisions.md

```
## D-001: <title>
Date: YYYY-MM-DD
Status: accepted | superseded by D-00N
Context: ...
Decision: ...
Consequences: ...
```

### journal.md

```
## Iteration <n> (YYYY-MM-DD)
Worked on: T-00X, T-00Y
Outcome: continue | complete | failed
Notes: what changed, what was learned, what the next iteration should know.
```

## Iteration protocol

1. Read every file in this directory before doing anything else.
2. Pick the next work according to `milestones.md`, `tasks.md` and `working-model.md`.
   Deciding what to batch, parallelise or delegate to subagents is your call.
3. Do the work. Follow `working-model.md` for branches, worktrees, commits and checks.
4. Update `tasks.md`, `milestones.md`, `decisions.md` and append to `journal.md`.
5. If you need the user, ask in chat and wait. The loop stays paused until you finish.
6. Report to t3loop with the callback given in your prompt, as the **last** action
   of the iteration.
