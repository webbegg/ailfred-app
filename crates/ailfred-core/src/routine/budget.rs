//! What a run spends: the tokens of each of its model's responses, as pi reports them. Each
//! assistant message's usage is cumulative while it streams (`message_update`'s `usage`) and
//! final at its end (`message_end`'s `message.usage`); the run's total is the finished ones'
//! plus the one streaming. Input, output and cache reads and writes all count (`totalTokens`).

use serde_json::Value;

/// The tokens a run has spent so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// The assistant messages that ended.
    done: u64,
    /// The one streaming, as last reported.
    current: u64,
}

impl Tokens {
    /// Takes in a record from pi.
    pub fn record(&mut self, record: &Value) {
        match record["type"].as_str() {
            Some("message_update") => {
                if let Some(total) = total_of(&record["usage"]) {
                    self.current = total;
                }
            }
            Some("message_end") if record["message"]["role"] == "assistant" => {
                let total = total_of(&record["message"]["usage"]).unwrap_or(self.current);
                self.done += total;
                self.current = 0;
            }
            _ => {}
        }
    }

    /// All of it so far.
    pub fn total(&self) -> u64 {
        self.done + self.current
    }
}

/// A usage's total: `totalTokens`, else the sum of its parts.
fn total_of(usage: &Value) -> Option<u64> {
    if let Some(total) = usage.get("totalTokens") {
        return total.as_u64();
    }
    let parts: Vec<u64> = ["input", "output", "cacheRead", "cacheWrite"].iter().filter_map(|k| usage.get(*k).and_then(Value::as_u64)).collect();
    (!parts.is_empty()).then(|| parts.iter().sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(total: u64) -> Value {
        json!({"type": "message_update", "usage": {"input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0, "totalTokens": total}, "assistantMessageEvent": {"type": "text_delta", "contentIndex": 0, "delta": "x"}})
    }

    fn end(role: &str, usage: Value) -> Value {
        json!({"type": "message_end", "message": {"role": role, "usage": usage}})
    }

    #[test]
    fn a_run_spends_each_finished_response_plus_the_one_streaming() {
        let mut t = Tokens::default();
        assert_eq!(t.total(), 0);
        t.record(&update(100));
        t.record(&update(150));
        assert_eq!(t.total(), 150, "cumulative while it streams, not added up");
        t.record(&end("assistant", json!({"totalTokens": 160})));
        assert_eq!(t.total(), 160, "the final count replaces the streaming one");
        t.record(&end("toolResult", json!({"totalTokens": 999})));
        t.record(&end("user", json!({})));
        assert_eq!(t.total(), 160, "only the model's responses spend");
        t.record(&update(40));
        assert_eq!(t.total(), 200);
        t.record(&end("assistant", json!({"input": 30, "output": 5, "cacheRead": 10, "cacheWrite": 5})));
        assert_eq!(t.total(), 210, "without totalTokens, its parts");
        t.record(&json!({"type": "agent_settled"}));
        assert_eq!(t.total(), 210);
    }

    #[test]
    fn a_response_ending_without_usage_keeps_what_it_reported_streaming() {
        let mut t = Tokens::default();
        t.record(&update(70));
        t.record(&end("assistant", json!(null)));
        assert_eq!(t.total(), 70);
        assert_eq!(total_of(&json!({"totalTokens": "lots"})), None);
    }
}
