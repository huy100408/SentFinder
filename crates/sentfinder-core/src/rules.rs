use crate::model::{FeedEvent, FeedKind, Platform, Rule, RuleAction, TriggerKind};

/// Pure rule evaluation. Does not apply side effects.
pub fn evaluate_rules(
    rules: &[Rule],
    event: &FeedEvent,
    device_platform: Platform,
) -> Vec<RuleAction> {
    let mut out = Vec::new();
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        if matches_trigger(&rule.trigger, event, device_platform) {
            out.push(rule.action.clone());
        }
    }
    out
}

fn matches_trigger(
    trigger: &crate::model::RuleTrigger,
    event: &FeedEvent,
    device_platform: Platform,
) -> bool {
    let kind_ok = match trigger.kind {
        TriggerKind::ImageDropped => event.kind == FeedKind::Image,
        TriggerKind::MessagePosted => event.kind == FeedKind::Message,
        TriggerKind::TaskCompleted => event.kind == FeedKind::TaskCompleted,
        TriggerKind::Mention => !event.mentions.is_empty(),
    };
    if !kind_ok {
        return false;
    }
    if let Some(p) = trigger.platform {
        if p != device_platform {
            return false;
        }
    }
    if let Some(ref from) = trigger.from_agent {
        let author = event.author.trim_start_matches('@');
        if !author.eq_ignore_ascii_case(from.trim_start_matches('@')) {
            return false;
        }
    }
    if let Some(ref contains) = trigger.contains {
        if !event
            .text
            .to_ascii_lowercase()
            .contains(&contains.to_ascii_lowercase())
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RuleActionKind, RuleTrigger};

    fn ev(kind: FeedKind, text: &str) -> FeedEvent {
        FeedEvent {
            id: "1".into(),
            ts: 1,
            kind,
            author: "user@dev".into(),
            device_id: "d".into(),
            text: text.into(),
            mentions: vec![],
            to_agents: vec![],
            attachments: vec![],
            task_id: None,
            approval_id: None,
            pipeline_run_id: None,
            report_path: None,
        }
    }

    #[test]
    fn image_dropped_windows_only() {
        let rule = Rule {
            id: "r1".into(),
            name: "img".into(),
            enabled: true,
            trigger: RuleTrigger {
                kind: TriggerKind::ImageDropped,
                platform: Some(Platform::Windows),
                from_agent: None,
                contains: None,
            },
            action: RuleAction {
                kind: RuleActionKind::ForwardToAgent,
                agent: Some("hermes".into()),
                prompt: Some("look".into()),
                pipeline_id: None,
            },
        };
        let mut e = ev(FeedKind::Image, "shot");
        e.attachments = vec!["ab.png".into()];
        let hit = evaluate_rules(&[rule.clone()], &e, Platform::Windows);
        assert_eq!(hit.len(), 1);
        let miss = evaluate_rules(&[rule], &e, Platform::Macos);
        assert!(miss.is_empty());
    }

    #[test]
    fn disabled_skipped() {
        let rule = Rule {
            id: "r".into(),
            name: "n".into(),
            enabled: false,
            trigger: RuleTrigger {
                kind: TriggerKind::MessagePosted,
                platform: None,
                from_agent: None,
                contains: None,
            },
            action: RuleAction {
                kind: RuleActionKind::AssignTask,
                agent: Some("hermes".into()),
                prompt: None,
                pipeline_id: None,
            },
        };
        assert!(evaluate_rules(&[rule], &ev(FeedKind::Message, "x"), Platform::Linux).is_empty());
    }
}
