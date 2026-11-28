use crate::codex::Turn;
use serde_json::Value;

/// Turns from `opencode session export <session>` output.
#[allow(clippy::type_complexity)]
pub fn parse_export(
    json: &str,
) -> Result<(Vec<Turn>, Option<String>, Option<String>), serde_json::Error> {
    let export: Value = serde_json::from_str(json)?;
    let mut turns = Vec::new();
    let mut prompt = String::new();
    let mut model = None;
    for message in export["messages"].as_array().into_iter().flatten() {
        match message["type"].as_str() {
            Some("user") => {
                let text = message["text"].as_str().unwrap_or("").trim();
                if !text.is_empty() {
                    prompt = text.to_owned();
                }
            }
            Some("assistant") => {
                if let Some(id) = message.pointer("/model/id").and_then(Value::as_str) {
                    model = Some(id.to_owned());
                }
                let text = message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|part| part["type"] == "text")
                    .filter_map(|part| part["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let text = text.trim();
                if !text.is_empty() {
                    turns.push(Turn {
                        prompt: prompt.clone(),
                        response: text.to_owned(),
                        at: None,
                    });
                }
            }
            _ => {}
        }
    }
    let session = export["info"]["id"].as_str().map(str::to_owned);
    Ok((turns, session, model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_content() {
        let json = r#"{"info":{"id":"ses_1"},"messages":[
            {"type":"user","text":"hi"},
            {"type":"assistant","model":{"id":"m"},"content":[{"type":"reasoning","text":"hmm"},{"type":"text","text":"hello"}]},
            {"type":"idle"}]}"#;
        let (turns, session, model) = parse_export(json).unwrap();
        assert_eq!(
            turns,
            vec![Turn {
                prompt: "hi".into(),
                response: "hello".into(),
                at: None,
            }]
        );
        assert_eq!(session.as_deref(), Some("ses_1"));
        assert_eq!(model.as_deref(), Some("m"));
    }
}
