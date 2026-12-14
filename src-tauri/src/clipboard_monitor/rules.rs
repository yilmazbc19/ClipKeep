use regex_lite::Regex;
use serde::{Deserialize, Serialize};

use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum ClipboardRuleAction {
    CleanUrlTracking,
    FormatJsonPretty,
    TrimWhitespace,
    SwitchProfile(String),
    MarkLocalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub process_contains: Option<String>,
    #[serde(default)]
    pub content_kind: Option<String>,
    #[serde(default)]
    pub content_regex: Option<String>,
    pub action: ClipboardRuleAction,
    #[serde(default)]
    pub rewrite_live_clipboard: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default)]
pub struct RuleEvalOutcome {
    pub modified_text: Option<String>,
    pub rewrite_live_clipboard: bool,
    pub mark_local_only: bool,
    pub switch_profile_id: Option<String>,
    pub matched_rule_count: usize,
}

pub fn validate_clipboard_rules(rules: &[ClipboardRule]) -> PanomResult<Vec<ClipboardRule>> {
    let mut cleaned = Vec::with_capacity(rules.len().min(64));
    for (idx, rule) in rules.iter().take(64).enumerate() {
        let id = if rule.id.trim().is_empty() {
            format!("rule-{}", idx + 1)
        } else {
            rule.id.trim().chars().take(64).collect()
        };
        let name = if rule.name.trim().is_empty() {
            format!("Kural {}", idx + 1)
        } else {
            rule.name.trim().chars().take(96).collect()
        };
        let process_contains = rule
            .process_contains
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(128).collect());
        let content_kind = rule
            .content_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let content_regex = rule
            .content_regex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|pat| {
                if pat.chars().count() > 512 {
                    return Err(PanomError::Config(
                        "Kural regex deseni 512 karakteri aşamaz".to_owned(),
                    ));
                }
                Regex::new(pat).map_err(|e| {
                    PanomError::Config(format!("Geçersiz kural regex deseni ({pat}): {e}"))
                })?;
                Ok::<_, PanomError>(pat.to_owned())
            })
            .transpose()?;
        let action = match &rule.action {
            ClipboardRuleAction::SwitchProfile(pid) => {
                let p = pid.trim();
                if p.is_empty() {
                    return Err(PanomError::Config(
                        "Profil değiştirme kuralında hedef profil seçilmelidir".to_owned(),
                    ));
                }
                ClipboardRuleAction::SwitchProfile(p.to_owned())
            }
            other => other.clone(),
        };
        cleaned.push(ClipboardRule {
            id,
            name,
            enabled: rule.enabled,
            process_contains,
            content_kind,
            content_regex,
            action,
            rewrite_live_clipboard: rule.rewrite_live_clipboard,
        });
    }
    Ok(cleaned)
}

#[must_use]
pub fn evaluate_clipboard_rules(
    rules: &[ClipboardRule],
    initial_text: &str,
    content_type: &str,
    source_app: Option<&str>,
) -> RuleEvalOutcome {
    let mut out = RuleEvalOutcome::default();
    let mut current = initial_text.to_owned();
    let proc_lower = source_app.map(|s| s.trim().to_ascii_lowercase());
    let kind_lower = content_type.trim().to_ascii_lowercase();

    for rule in rules {
        if !rule.enabled {
            continue;
        }
        if let Some(ref needle) = rule.process_contains {
            let needle_l = needle.to_ascii_lowercase();
            let Some(ref proc_l) = proc_lower else {
                continue;
            };
            if !proc_l.contains(&needle_l) {
                continue;
            }
        }
        if let Some(ref target_kind) = rule.content_kind
            && target_kind != &kind_lower
        {
            continue;
        }
        if let Some(ref pat) = rule.content_regex {
            let Ok(re) = Regex::new(pat) else {
                continue;
            };
            if !re.is_match(&current) {
                continue;
            }
        }

        out.matched_rule_count += 1;
        match &rule.action {
            ClipboardRuleAction::CleanUrlTracking => {
                let next = crate::transforms::core_ops::clean_url_tracking(&current);
                if next != current && !next.is_empty() {
                    current = next;
                    out.rewrite_live_clipboard |= rule.rewrite_live_clipboard;
                }
            }
            ClipboardRuleAction::FormatJsonPretty => {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(current.trim())
                    && let Ok(pretty) = serde_json::to_string_pretty(&val)
                    && pretty != current
                {
                    current = pretty;
                    out.rewrite_live_clipboard |= rule.rewrite_live_clipboard;
                }
            }
            ClipboardRuleAction::TrimWhitespace => {
                let trimmed = current.trim();
                if trimmed != current && !trimmed.is_empty() {
                    trimmed.to_owned().clone_into(&mut current);
                    out.rewrite_live_clipboard |= rule.rewrite_live_clipboard;
                }
            }
            ClipboardRuleAction::SwitchProfile(profile_id) => {
                out.switch_profile_id = Some(profile_id.clone());
            }
            ClipboardRuleAction::MarkLocalOnly => {
                out.mark_local_only = true;
            }
        }
    }

    if current != initial_text {
        out.modified_text = Some(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_clean_utm_and_format_json_safely() {
        let rules = vec![
            ClipboardRule {
                id: "r1".to_owned(),
                name: "UTM Temizle".to_owned(),
                enabled: true,
                process_contains: Some("chrome".to_owned()),
                content_kind: Some("url".to_owned()),
                content_regex: None,
                action: ClipboardRuleAction::CleanUrlTracking,
                rewrite_live_clipboard: true,
            },
            ClipboardRule {
                id: "r2".to_owned(),
                name: "JSON Biçimle".to_owned(),
                enabled: true,
                process_contains: None,
                content_kind: None,
                content_regex: Some(r"^\s*\{" .to_owned()),
                action: ClipboardRuleAction::FormatJsonPretty,
                rewrite_live_clipboard: false,
            },
        ];

        let url_out = evaluate_clipboard_rules(
            &rules,
            "https://example.com/item?id=9&utm_source=x&fbclid=abc",
            "url",
            Some("chrome.exe"),
        );
        assert_eq!(
            url_out.modified_text.as_deref(),
            Some("https://example.com/item?id=9")
        );
        assert!(url_out.rewrite_live_clipboard);

        let json_out = evaluate_clipboard_rules(&rules, r#"{"a":1,"b":2}"#, "text", None);
        assert!(
            json_out
                .modified_text
                .as_deref()
                .is_some_and(|s| s.contains('\n'))
        );
        assert!(!json_out.rewrite_live_clipboard);
    }

    #[test]
    fn validate_clipboard_rules_rejects_bad_regex() {
        let invalid = vec![ClipboardRule {
            id: "bad".to_owned(),
            name: "Bozuk".to_owned(),
            enabled: true,
            process_contains: None,
            content_kind: None,
            content_regex: Some("([unclosed".to_owned()),
            action: ClipboardRuleAction::TrimWhitespace,
            rewrite_live_clipboard: false,
        }];
        assert!(validate_clipboard_rules(&invalid).is_err());
    }
}
