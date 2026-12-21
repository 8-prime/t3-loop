//! Prompt rendering. Templates live in `templates/` and use `{{name}}` placeholders.

use crate::layout;

const SETUP: &str = include_str!("../templates/setup_prompt.md");
const ITERATION: &str = include_str!("../templates/iteration_prompt.md");
const CONTINUATION: &str = include_str!("../templates/continuation_prompt.md");

fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

pub fn setup(loop_name: &str, brief: &str, layout_dir: &str) -> String {
    let brief = if brief.trim().is_empty() {
        "(No brief given. Ask the user what this loop should achieve.)"
    } else {
        brief
    };
    render(
        SETUP,
        &[
            ("loop_name", loop_name),
            ("brief", brief),
            ("layout", &layout::render_for_prompt(layout_dir)),
        ],
    )
}

pub fn iteration(
    loop_name: &str,
    number: u32,
    layout_dir: &str,
    report_url: &str,
    report_token: &str,
) -> String {
    render(
        ITERATION,
        &[
            ("loop_name", loop_name),
            ("iteration", &number.to_string()),
            ("layout_dir", layout_dir),
            ("report_url", report_url),
            ("report_token", report_token),
        ],
    )
}

/// The message that starts an iteration inside a thread kept from the previous one.
pub fn continuation(
    loop_name: &str,
    number: u32,
    layout_dir: &str,
    report_url: &str,
    report_token: &str,
) -> String {
    render(
        CONTINUATION,
        &[
            ("loop_name", loop_name),
            ("iteration", &number.to_string()),
            ("layout_dir", layout_dir),
            ("report_url", report_url),
            ("report_token", report_token),
        ],
    )
}

pub fn setup_invalid(problems: &[String]) -> String {
    let list = problems
        .iter()
        .map(|p| format!("- {p}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "t3loop could not start the loop because the `.t3loop/` layout is invalid:\n\n{list}\n\n\
         Fix these problems, show the user what changed, and ask them to settle this \
         thread again."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_placeholders_left() {
        let s = setup("demo", "build it", ".t3loop");
        assert!(!s.contains("{{"), "{s}");
        assert!(s.contains("working-model.md"));
        let i = iteration("demo", 3, ".t3loop", "http://x/v1/report", "tok");
        assert!(!i.contains("{{"), "{i}");
        assert!(i.contains("Bearer tok"));
        assert!(i.contains("iteration **3**"));
        let c = continuation("demo", 4, ".t3loop", "http://x/v1/report", "tok2");
        assert!(!c.contains("{{"), "{c}");
        assert!(c.contains("Bearer tok2"));
        assert!(c.contains("iteration **4**"));
    }
}
