use std::time::Duration;

pub const MAX_RESUME_ATTEMPTS: u32 = 5;
const DEFAULT_BACKOFF_MS: u64 = 100;
const MAX_BACKOFF_MS: u64 = 2_000;
const MAX_RETRY_MS: u64 = 30_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    pub id: Option<String>,
    pub retry_ms: Option<u64>,
    pub data: String,
}

pub fn next_event(bytes: &[u8]) -> Option<(usize, SseEvent)> {
    let mut start = 0;
    let mut event = SseEvent::default();
    let mut data = Vec::new();
    loop {
        let end = start
            + bytes[start..]
                .iter()
                .position(|byte| matches!(byte, b'\r' | b'\n'))?;
        let line = &bytes[start..end];
        start = end
            + if bytes[end] == b'\r' && bytes.get(end + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
        if line.is_empty() {
            event.data = data.join("\n");
            return Some((start, event));
        }
        if let Some(value) = field(line, b"data:") {
            data.push(value);
        } else if let Some(value) = field(line, b"id:") {
            event.id = Some(value).filter(|value| !value.contains('\0'));
        } else if let Some(value) = field(line, b"retry:") {
            event.retry_ms = value.parse().ok().or(event.retry_ms);
        }
    }
}

fn field(line: &[u8], name: &[u8]) -> Option<String> {
    let value = line.strip_prefix(name)?;
    Some(String::from_utf8_lossy(value.strip_prefix(b" ").unwrap_or(value)).into_owned())
}

#[derive(Debug, Default)]
pub struct StreamState {
    last_event_id: Option<String>,
    retry_ms: Option<u64>,
    attempts: u32,
}

impl StreamState {
    pub fn observe(&mut self, event: &SseEvent) {
        if let Some(id) = &event.id {
            self.last_event_id = Some(id.clone());
        }
        if event.retry_ms.is_some() {
            self.retry_ms = event.retry_ms;
        }
    }

    pub fn decide(&mut self) -> ResumeDecision {
        let Some(last_event_id) = self.last_event_id.clone().filter(|id| !id.is_empty()) else {
            return ResumeDecision::NoEventId;
        };
        if self.attempts >= MAX_RESUME_ATTEMPTS {
            return ResumeDecision::Exhausted;
        }
        let delay_ms = self.retry_ms.map_or_else(
            || (DEFAULT_BACKOFF_MS << self.attempts).min(MAX_BACKOFF_MS),
            |retry| retry.min(MAX_RETRY_MS),
        );
        self.attempts += 1;
        ResumeDecision::Resume {
            last_event_id,
            delay: Duration::from_millis(delay_ms),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResumeDecision {
    Resume {
        last_event_id: String,
        delay: Duration,
    },
    NoEventId,
    Exhausted,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_support_split_frames_and_line_endings() {
        for ending in ["\n", "\r\n", "\r"] {
            let event = format!(
                ": heartbeat{ending}data: {{\"jsonrpc\":{ending}data: \"2.0\"}}{ending}{ending}"
            );
            assert_eq!(
                next_event(event.as_bytes()),
                Some((
                    event.len(),
                    SseEvent {
                        data: "{\"jsonrpc\":\n\"2.0\"}".into(),
                        ..SseEvent::default()
                    }
                ))
            );
            assert_eq!(
                next_event(event.trim_end_matches(['\r', '\n']).as_bytes()),
                None
            );
        }
    }

    #[test]
    fn events_carry_id_and_retry() {
        let (_, event) = next_event(b"id: 7\nretry: 250\ndata: x\n\n").unwrap();
        assert_eq!(event.id.as_deref(), Some("7"));
        assert_eq!(event.retry_ms, Some(250));
        let (_, event) = next_event(b"retry: soon\nid\ndata: x\n\n").unwrap();
        assert_eq!(event.id, None);
        assert_eq!(event.retry_ms, None);
    }

    #[test]
    fn priming_event_without_data_still_sets_the_id() {
        let (_, event) = next_event(b"id: p1\ndata:\n\n").unwrap();
        let mut state = StreamState::default();
        state.observe(&event);
        assert!(matches!(state.decide(), ResumeDecision::Resume { .. }));
    }

    #[test]
    fn no_event_id_means_no_resume() {
        let mut state = StreamState::default();
        state.observe(&next_event(b"retry: 5\ndata: x\n\n").unwrap().1);
        assert_eq!(state.decide(), ResumeDecision::NoEventId);
    }

    #[test]
    fn resume_uses_last_id_and_server_retry() {
        let mut state = StreamState::default();
        state.observe(&next_event(b"id: a\nretry: 40\ndata: x\n\n").unwrap().1);
        state.observe(&next_event(b"id: b\ndata: x\n\n").unwrap().1);
        assert_eq!(
            state.decide(),
            ResumeDecision::Resume {
                last_event_id: "b".into(),
                delay: Duration::from_millis(40)
            }
        );
    }

    #[test]
    fn backoff_doubles_to_a_cap_and_budget_is_bounded() {
        let mut state = StreamState::default();
        state.observe(&next_event(b"id: a\ndata: x\n\n").unwrap().1);
        let delays: Vec<_> = (0..MAX_RESUME_ATTEMPTS)
            .map(|_| match state.decide() {
                ResumeDecision::Resume { delay, .. } => delay.as_millis(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(delays, [100, 200, 400, 800, 1600]);
        assert_eq!(state.decide(), ResumeDecision::Exhausted);
    }
}
