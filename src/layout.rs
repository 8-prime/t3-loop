//! The fixed `.t3loop/` layout: templates, validation and progress parsing.

use std::path::Path;

use serde::Serialize;

/// Template files in the order they are presented to the setup agent.
pub const FILES: &[(&str, &str)] = &[
    ("README.md", include_str!("../templates/layout/README.md")),
    ("goal.md", include_str!("../templates/layout/goal.md")),
    (
        "working-model.md",
        include_str!("../templates/layout/working-model.md"),
    ),
    (
        "milestones.md",
        include_str!("../templates/layout/milestones.md"),
    ),
    ("tasks.md", include_str!("../templates/layout/tasks.md")),
    (
        "decisions.md",
        include_str!("../templates/layout/decisions.md"),
    ),
    ("journal.md", include_str!("../templates/layout/journal.md")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Open,
    InProgress,
    Done,
    Blocked,
}

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub status: TaskStatus,
    pub milestone: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Milestone {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Progress {
    pub milestones: Vec<Milestone>,
    pub tasks: Vec<Task>,
    pub open: usize,
    pub in_progress: usize,
    pub done: usize,
    pub blocked: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Validation {
    Valid {
        progress: Progress,
    },
    Invalid {
        problems: Vec<String>,
    },
    /// The workspace is not visible to t3loop (e.g. not mounted into the sidecar).
    Unavailable {
        path: String,
    },
}

pub fn validate(project_root: &Path, layout_dir: &str) -> Validation {
    if !project_root.is_dir() {
        return Validation::Unavailable {
            path: project_root.display().to_string(),
        };
    }
    let dir = project_root.join(layout_dir);
    let mut problems = Vec::new();
    let mut read = |name: &str| -> Option<String> {
        match std::fs::read_to_string(dir.join(name)) {
            Ok(s) => Some(s),
            Err(_) => {
                problems.push(format!("missing {layout_dir}/{name}"));
                None
            }
        }
    };
    let contents: Vec<(&str, Option<String>)> =
        FILES.iter().map(|(name, _)| (*name, read(name))).collect();
    let get = |n: &str| {
        contents
            .iter()
            .find(|(name, _)| *name == n)
            .and_then(|(_, c)| c.as_deref())
    };

    let milestones = get("milestones.md")
        .map(parse_milestones)
        .unwrap_or_default();
    let (tasks, task_problems) = get("tasks.md").map(parse_tasks).unwrap_or_default();
    problems.extend(task_problems);

    if get("milestones.md").is_some() && milestones.is_empty() {
        problems.push("milestones.md defines no `## M<n>: <title>` milestones".into());
    }
    if get("tasks.md").is_some() && tasks.is_empty() {
        problems.push("tasks.md contains no tasks".into());
    }
    for file in ["goal.md", "working-model.md", "milestones.md", "tasks.md"] {
        if get(file).is_some_and(|c| c.contains("<title>") || c.contains("<one paragraph")) {
            problems.push(format!("{file} still contains template placeholders"));
        }
    }

    if !problems.is_empty() {
        return Validation::Invalid { problems };
    }
    let count = |s| tasks.iter().filter(|t| t.status == s).count();
    Validation::Valid {
        progress: Progress {
            open: count(TaskStatus::Open),
            in_progress: count(TaskStatus::InProgress),
            done: count(TaskStatus::Done),
            blocked: count(TaskStatus::Blocked),
            milestones,
            tasks,
        },
    }
}

/// `## M1: Title` headings, each optionally followed by a `Status: x` line.
pub fn parse_milestones(src: &str) -> Vec<Milestone> {
    let mut out: Vec<Milestone> = Vec::new();
    for line in src.lines() {
        let line = line.trim();
        if let Some((id, title)) = parse_heading(line, 'M') {
            out.push(Milestone {
                id,
                title,
                status: None,
            });
        } else if let Some(status) = line.strip_prefix("Status:")
            && let Some(m) = out.last_mut()
            && m.status.is_none()
        {
            m.status = Some(status.trim().to_owned());
        }
    }
    out
}

/// Task lines `- [ ] T-001 Title` grouped under `## M<n>: …` headings.
pub fn parse_tasks(src: &str) -> (Vec<Task>, Vec<String>) {
    let mut tasks = Vec::new();
    let mut problems = Vec::new();
    let mut milestone = None;
    for (n, raw) in src.lines().enumerate() {
        // Indented lines are free-form notes.
        if raw.starts_with([' ', '\t']) {
            continue;
        }
        let line = raw.trim_end();
        if let Some((id, _)) = parse_heading(line, 'M') {
            milestone = Some(id);
            continue;
        }
        let Some(rest) = line.strip_prefix("- [") else {
            continue;
        };
        let mut chars = rest.chars();
        let (Some(mark), Some(']')) = (chars.next(), chars.next()) else {
            problems.push(format!("tasks.md:{}: malformed checkbox: {line}", n + 1));
            continue;
        };
        let status = match mark {
            ' ' => TaskStatus::Open,
            '~' => TaskStatus::InProgress,
            'x' | 'X' => TaskStatus::Done,
            '!' => TaskStatus::Blocked,
            other => {
                problems.push(format!(
                    "tasks.md:{}: unknown task state `[{other}]`",
                    n + 1
                ));
                continue;
            }
        };
        let body = chars.as_str().trim();
        let (id, title) = body.split_once(' ').unwrap_or((body, ""));
        if !is_id(id, "T-") {
            problems.push(format!(
                "tasks.md:{}: expected a `T-<number>` id after the checkbox: {line}",
                n + 1
            ));
            continue;
        }
        tasks.push(Task {
            id: id.to_owned(),
            title: title.trim().to_owned(),
            status,
            milestone: milestone.clone(),
        });
    }
    let mut seen = std::collections::HashSet::new();
    for t in &tasks {
        if !seen.insert(&t.id) {
            problems.push(format!("tasks.md: duplicate task id {}", t.id));
        }
    }
    (tasks, problems)
}

fn parse_heading(line: &str, prefix: char) -> Option<(String, String)> {
    let rest = line.strip_prefix("## ")?;
    let (id, title) = rest.split_once(':')?;
    let id = id.trim();
    (id.starts_with(prefix) && id[1..].chars().all(|c| c.is_ascii_digit()) && id.len() > 1)
        .then(|| (id.to_owned(), title.trim().to_owned()))
}

fn is_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The layout rendered as a Markdown section for the setup prompt.
pub fn render_for_prompt(layout_dir: &str) -> String {
    let mut out = String::new();
    for (name, body) in FILES {
        let note = if *name == "README.md" {
            " (copy verbatim)"
        } else {
            ""
        };
        out.push_str(&format!(
            "### `{layout_dir}/{name}`{note}\n\n````markdown\n{body}````\n\n"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tasks_and_milestones() {
        let tasks = "# Tasks\n\n## M1: Core\n- [ ] T-001 Do a\n  note line\n- [x] T-002 Do b\n\n## M2: More\n- [~] T-003 c\n- [!] T-004 d (blocked: x)\n";
        let (t, p) = parse_tasks(tasks);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(t.len(), 4);
        assert_eq!(t[0].milestone.as_deref(), Some("M1"));
        assert_eq!(t[2].status, TaskStatus::InProgress);
        assert_eq!(t[3].milestone.as_deref(), Some("M2"));

        let ms = parse_milestones("## M1: Core\nStatus: active\n\n## M2: More\n");
        assert_eq!(ms.len(), 2);
        assert_eq!(ms[0].status.as_deref(), Some("active"));
        assert_eq!(ms[1].status, None);
    }

    #[test]
    fn flags_malformed_tasks() {
        let (_, p) = parse_tasks("- [?] T-1 x\n- [ ] no id\n- [ ] T-2 a\n- [ ] T-2 b\n");
        assert_eq!(p.len(), 3, "{p:?}");
    }

    #[test]
    fn validates_directory() {
        let dir = std::env::temp_dir().join(format!("t3loop-layout-{}", uuid::Uuid::new_v4()));
        let l = dir.join(".t3loop");
        std::fs::create_dir_all(&l).unwrap();

        // Raw templates are rejected: placeholders still present.
        for (name, body) in FILES {
            std::fs::write(l.join(name), body).unwrap();
        }
        assert!(matches!(
            validate(&dir, ".t3loop"),
            Validation::Invalid { .. }
        ));

        std::fs::write(l.join("goal.md"), "# Goal\nShip it.\n").unwrap();
        std::fs::write(
            l.join("working-model.md"),
            "# Working model\nRoot checkout.\n",
        )
        .unwrap();
        std::fs::write(l.join("milestones.md"), "## M1: Core\nStatus: active\n").unwrap();
        std::fs::write(
            l.join("tasks.md"),
            "## M1: Core\n- [ ] T-001 a\n- [x] T-002 b\n",
        )
        .unwrap();
        match validate(&dir, ".t3loop") {
            Validation::Valid { progress } => {
                assert_eq!((progress.open, progress.done), (1, 1));
            }
            other => panic!("{other:?}"),
        }

        std::fs::remove_file(l.join("journal.md")).unwrap();
        assert!(matches!(
            validate(&dir, ".t3loop"),
            Validation::Invalid { .. }
        ));
        assert!(matches!(
            validate(&dir.join("nope"), ".t3loop"),
            Validation::Unavailable { .. }
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
