use crate::model::{HandoffInput, Task};

const MAX_WORDS: usize = 249;
const MAX_LIST: usize = 8;

pub fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

/// Render a handoff markdown document with the four required sections.
/// Whole document is guaranteed < 250 whitespace-split words.
pub fn render_handoff(task: &Task, input: &HandoffInput) -> String {
    let files = cap_list(&input.files_changed);
    let atts = cap_list(&input.attachments);
    let mut summary = input.summary.trim().to_string();
    let mut next = input.next_action.trim().to_string();

    let mut doc = assemble(&task.title, &task.id, &summary, &files, &atts, &next);
    if word_count(&doc) < 250 {
        return doc;
    }

    summary = fit_words(
        &summary,
        remaining_budget(&task.title, &task.id, "", &files, &atts, &next),
    );
    doc = assemble(&task.title, &task.id, &summary, &files, &atts, &next);
    if word_count(&doc) < 250 {
        return doc;
    }

    next = fit_words(
        &next,
        remaining_budget(&task.title, &task.id, &summary, &files, &atts, ""),
    );
    assemble(&task.title, &task.id, &summary, &files, &atts, &next)
}

fn remaining_budget(
    title: &str,
    id: &str,
    summary: &str,
    files: &str,
    atts: &str,
    next: &str,
) -> usize {
    let doc = assemble(title, id, summary, files, atts, next);
    let used = word_count(&doc);
    MAX_WORDS.saturating_sub(used)
}

fn assemble(title: &str, id: &str, summary: &str, files: &str, atts: &str, next: &str) -> String {
    format!(
        "# Handoff: {title} ({id})\n\n## Summary\n{summary}\n\n## Files Changed\n{files}\n\n## Attachments\n{atts}\n\n## Next Action\n{next}\n"
    )
}

fn cap_list(items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    if items.len() <= MAX_LIST {
        return items
            .iter()
            .map(|i| format!("- {i}"))
            .collect::<Vec<_>>()
            .join("\n");
    }
    let mut lines: Vec<String> = items
        .iter()
        .take(MAX_LIST)
        .map(|i| format!("- {i}"))
        .collect();
    lines.push(format!("- …and {} more", items.len() - MAX_LIST));
    lines.join("\n")
}

fn fit_words(text: &str, budget: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= budget && word_count(text) < 250 {
        return text.to_string();
    }
    if budget == 0 {
        return String::new();
    }
    if budget == 1 {
        return "…".to_string();
    }
    let keep = budget.saturating_sub(1);
    let mut s = words
        .iter()
        .take(keep)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if keep < words.len() {
        if s.is_empty() {
            s = "…".to_string();
        } else {
            s.push_str(" …");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TaskStatus;

    fn task() -> Task {
        Task {
            id: "t-deadbeef".into(),
            title: "Ship it".into(),
            description: String::new(),
            assigned_to: "hermes".into(),
            assigned_device_id: None,
            created_by: "user".into(),
            status: TaskStatus::InProgress,
            handoff_report: None,
            pipeline_run_id: None,
            pipeline_step: None,
            approval_id: None,
            attachments: vec![],
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        }
    }

    #[test]
    fn four_sections_and_word_cap() {
        let huge: String = (0..400).map(|i| format!("word{i} ")).collect();
        let files: Vec<String> = (0..20).map(|i| format!("f{i}.rs")).collect();
        let atts: Vec<String> = (0..20).map(|i| format!("a{i}.png")).collect();
        let input = HandoffInput {
            summary: huge.clone(),
            files_changed: files,
            attachments: atts,
            next_action: huge,
        };
        let md = render_handoff(&task(), &input);
        assert!(md.starts_with("# Handoff: Ship it (t-deadbeef)"));
        assert!(md.contains("## Summary"));
        assert!(md.contains("## Files Changed"));
        assert!(md.contains("## Attachments"));
        assert!(md.contains("## Next Action"));
        assert!(word_count(&md) < 250, "word_count={}", word_count(&md));
        assert!(md.contains("…and 12 more"));
    }
}
