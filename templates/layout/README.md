# .t3loop

This directory is the persistent memory of a **t3loop** agent loop. Each
iteration does a slice of work, writes its results back here, and reports to
t3loop. t3loop runs a few iterations in the same thread while its context is
still small, then starts a fresh thread that rebuilds its context from these
files. Assume any iteration may be the last in its thread: the state must live
here, not in the conversation.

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
| `journal.md`       | Recent log, one entry per iteration (last ~5 entries).         | iterations                   |
| `journal-archive.md` | Older journal entries, moved out of `journal.md`. Optional; not read at start. | iterations |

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

1. In a fresh thread, read `working-model.md`, `milestones.md`, `tasks.md` and
   `journal.md`. Read `goal.md` and `decisions.md` only when the task needs them
   (scope questions, an earlier decision). Never read `journal-archive.md` at start.
   In a continued thread, re-read only `tasks.md` and what changed.
2. Pick the next work according to `milestones.md`, `tasks.md` and `working-model.md`.
   Deciding what to batch, parallelise or delegate to subagents is your call.
3. Do the work. Follow `working-model.md` for branches, worktrees, commits and checks.
4. Update `tasks.md`, `milestones.md`, `decisions.md` and append to `journal.md`.
   When `journal.md` has more than 5 entries, move the oldest to the end of
   `journal-archive.md` (create it with a `# Journal archive` heading).
5. If you need the user, ask in chat and wait. The loop stays paused until you finish.
6. Report to t3loop with the callback given in your prompt, as the **last** action
   of the iteration. Set `"fresh_thread": true` if the next task needs mostly
   different code than you have loaded, or your context feels large.

## Keeping context small

Every call an agent makes re-sends its whole context, so a large context makes
every later step expensive.

- Read code with `grep` and line ranges (`sed -n`, `Read` with offset/limit), not
  whole files. Read a whole file only when you will change most of it.
- Hand broad searches ("where is X handled", "how does Y work") and long
  documents (specs, logs) to an Explore subagent and keep only its summary.
- Do not print large outputs twice. Filter test and build output (`tail`, `grep`).
- Keep these files short: they are read by every fresh thread. Put long-lived
  knowledge in the project's own docs and link to it.
