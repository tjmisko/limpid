use crate::codex::Turn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone)]
pub struct Message<'a> {
    pub role: Role,
    pub text: &'a str,
}

fn remove_tagged(text: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&open) {
        result.push_str(&rest[..start]);
        let after_start = &rest[start + open.len()..];
        let Some(end) = after_start.find(&close) else {
            result.push_str(&rest[start..]);
            return result;
        };
        rest = &after_start[end + close.len()..];
    }
    result.push_str(rest);
    result
}

pub fn prompt_text(text: &str) -> String {
    remove_tagged(text, "system-reminder").trim().to_owned()
}

fn starts_turn(message: &Message<'_>) -> bool {
    if message.role != Role::User {
        return false;
    }
    let mut text = prompt_text(message.text);
    for tag in [
        "local-command-stdout",
        "local-command-stderr",
        "local-command-caveat",
    ] {
        text = remove_tagged(&text, tag);
    }
    !text.trim().is_empty()
}

pub fn is_read_invocation(prompt: &str) -> bool {
    let text = prompt.trim();
    if let Some(rest) = text.strip_prefix("/read") {
        return rest.is_empty() || rest.starts_with(char::is_whitespace);
    }
    let Some(rest) = text.strip_prefix("<command-name>") else {
        return false;
    };
    let Some((name, _)) = rest.split_once("</command-name>") else {
        return false;
    };
    name.trim().trim_start_matches('/') == "read"
}

pub fn collect_turns(messages: &[Message<'_>]) -> Vec<Turn> {
    collect_timed_turns(messages, &[])
}

/// [`collect_turns`], with `times[i]` the timestamp of `messages[i]`. A
/// missing entry means the time is unknown.
fn collect_timed_turns(messages: &[Message<'_>], times: &[Option<&str>]) -> Vec<Turn> {
    let mut opened = Vec::new();
    let mut prompt = String::new();
    for (position, message) in messages.iter().enumerate() {
        if starts_turn(message) && !is_read_invocation(&prompt_text(message.text)) {
            prompt = prompt_text(message.text);
        } else if message.role == Role::Assistant && !message.text.trim().is_empty() {
            // A prompt can receive several readable replies: progress before a
            // tool call, an answer, then a background-agent follow-up. The
            // plugin's message rows need not contain a user prompt between
            // them. Index each reply instead of overwriting the previous one.
            opened.push(Turn {
                prompt: prompt.clone(),
                response: message.text.trim().into(),
                at: times.get(position).copied().flatten().map(str::to_owned),
            });
        }
    }
    opened
}

/// Main-thread turns from a Claude Code transcript file.
pub fn parse_transcript(jsonl: &str) -> (Vec<Turn>, Option<String>, Option<String>) {
    let entries: Vec<serde_json::Value> = jsonl
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|entry| {
            matches!(entry["type"].as_str(), Some("user" | "assistant"))
                && entry["isSidechain"] != true
                && entry["isMeta"] != true
        })
        .collect();
    // An assistant reply is one record per content block; the text block's
    // own record carries the time the reply was written.
    let times: Vec<Option<&str>> = entries
        .iter()
        .map(|entry| entry["timestamp"].as_str())
        .collect();
    let texts: Vec<(Role, String)> = entries
        .iter()
        .map(|entry| {
            let role = if entry["type"] == "user" {
                Role::User
            } else {
                Role::Assistant
            };
            let content = &entry["message"]["content"];
            let text = match content.as_str() {
                Some(text) => text.to_owned(),
                None => content
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|part| part["type"] == "text")
                    .filter_map(|part| part["text"].as_str())
                    .collect(),
            };
            (role, text)
        })
        .collect();
    let messages: Vec<Message<'_>> = texts
        .iter()
        .map(|(role, text)| Message { role: *role, text })
        .collect();
    let session = entries
        .iter()
        .rev()
        .find_map(|e| e["sessionId"].as_str())
        .map(str::to_owned);
    let model = entries
        .iter()
        .rev()
        .find_map(|e| e.pointer("/message/model")?.as_str())
        .map(str::to_owned);
    (collect_timed_turns(&messages, &times), session, model)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn user(text: &str) -> Message<'_> {
        Message {
            role: Role::User,
            text,
        }
    }
    fn assistant(text: &str) -> Message<'_> {
        Message {
            role: Role::Assistant,
            text,
        }
    }

    #[test]
    fn preserves_each_assistant_response_without_counting_read_commands() {
        let messages = [
            user("first"),
            assistant("Working"),
            user(""),
            assistant("Done"),
            user("/read 0"),
        ];
        assert_eq!(
            collect_turns(&messages),
            vec![
                Turn {
                    prompt: "first".into(),
                    response: "Working".into(),
                    at: None,
                },
                Turn {
                    prompt: "first".into(),
                    response: "Done".into(),
                    at: None,
                },
            ]
        );
        assert_eq!(
            collect_turns(&[assistant("orphan"), user("q"), assistant("a")]).len(),
            2
        );
        assert!(collect_turns(&[user("q"), assistant(" ")]).is_empty());
    }

    #[test]
    fn strips_reminders_and_local_output() {
        let messages = [
            user("<system-reminder>multi\nline</system-reminder>real question"),
            assistant("answer"),
            user("<local-command-stdout>output</local-command-stdout>"),
            assistant("later"),
        ];
        assert_eq!(
            collect_turns(&messages),
            vec![
                Turn {
                    prompt: "real question".into(),
                    response: "answer".into(),
                    at: None,
                },
                Turn {
                    prompt: "real question".into(),
                    response: "later".into(),
                    at: None,
                },
            ]
        );
    }

    #[test]
    fn should_take_each_turn_time_from_its_assistant_record_when_parsing_a_transcript() {
        let transcript = [
            r#"{"type":"user","timestamp":"2026-11-28T10:00:00.000Z","sessionId":"s","message":{"role":"user","content":"first"}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-28T10:00:05.000Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hm"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-28T10:00:09.000Z","message":{"role":"assistant","model":"opus","content":[{"type":"text","text":"answer one"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-28T10:00:12.000Z","message":{"role":"assistant","content":[{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"user","timestamp":"2026-11-28T10:01:00.000Z","message":{"role":"user","content":"second"}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"untimed"}]}}"#,
        ]
        .join("\n");
        let (turns, session, model) = parse_transcript(&transcript);
        assert_eq!(session.as_deref(), Some("s"));
        assert_eq!(model.as_deref(), Some("opus"));
        assert_eq!(
            turns,
            vec![
                Turn {
                    prompt: "first".into(),
                    response: "answer one".into(),
                    at: Some("2026-11-28T10:00:09.000Z".into()),
                },
                Turn {
                    prompt: "second".into(),
                    response: "untimed".into(),
                    at: None,
                },
            ]
        );
    }

    #[test]
    fn handles_tagged_and_bare_read_invocations() {
        assert!(is_read_invocation(
            "<command-name>/read</command-name>\n<command-args>1</command-args>"
        ));
        assert!(is_read_invocation("/read"));
        assert!(!is_read_invocation("/readme"));
        assert!(!is_read_invocation("what does /read do?"));
        let messages = [
            user("q"),
            assistant("a"),
            user("/read 0"),
            assistant("opened"),
            user("next"),
            assistant("b"),
            user("/read"),
        ];
        assert_eq!(
            collect_turns(&messages)
                .iter()
                .map(|turn| turn.response.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "opened", "b"]
        );
    }

    #[test]
    fn matches_transcript_edge_cases_from_read_tests() {
        assert!(collect_turns(&[]).is_empty());
        assert_eq!(
            collect_turns(&[user("hi"), assistant("hello")])[0].prompt,
            "hi"
        );
        assert_eq!(
            collect_turns(&[
                user("do it"),
                assistant("Let me look."),
                user(""),
                assistant("Still looking."),
                user(""),
                assistant("Done: the answer."),
            ])
            .iter()
            .map(|turn| turn.response.as_str())
            .collect::<Vec<_>>(),
            vec!["Let me look.", "Still looking.", "Done: the answer."]
        );
        assert_eq!(
            collect_turns(&[user("go"), assistant("Working."), assistant("")])[0].response,
            "Working."
        );
        assert!(collect_turns(&[user("q")]).is_empty());
        assert!(collect_turns(&[user("q"), assistant("  \n")]).is_empty());
        let long = "x".repeat(200_000);
        let response = format!("{long}\nλ → ∑");
        let turns = collect_turns(&[user("日本語 prompt 🎉 ünïcode"), assistant(&response)]);
        assert_eq!(turns[0].prompt, "日本語 prompt 🎉 ünïcode");
        assert_eq!(turns[0].response, response);
        assert_eq!(
            collect_turns(&[
                user("<system-reminder>multi\nline</system-reminder> real <system-reminder>x</system-reminder>"),
                assistant("answer"),
            ])[0]
                .prompt,
            "real"
        );
        assert_eq!(
            collect_turns(&[user("what does /read do?"), assistant("it opens pages")]).len(),
            1
        );
        assert_eq!(
            collect_turns(&[user("<command-name>/readme</command-name>"), assistant("x")]).len(),
            1
        );
    }
}
