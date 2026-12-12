use super::*;

impl RunRecord {
    pub(crate) fn push(&mut self, stream: LogStream, text: String) {
        // Single chokepoint for the in-memory buffer, the broadcast stream,
        // and the persisted system log below.
        let text = redact_secrets(&text);
        if stream == LogStream::System {
            let path = run_system_log_path(&self.info.id);
            let _ = append_line(&path, &text);
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        let ts = now_ms();
        let line = LogLine {
            seq,
            stream,
            text: text.clone(),
            ts,
        };
        self.buffer.push_back(line);
        while self.buffer.len() > LOG_BUFFER_CAP {
            self.buffer.pop_front();
        }
        let _ = self.tx.send(RunEvent::Line {
            seq,
            stream,
            text,
            ts,
        });
    }

    pub(crate) fn push_system(&mut self, text: &str) {
        self.push(LogStream::System, text.to_string());
    }

    pub(crate) fn file_end(&self) -> u64 {
        run_log_path(&self.info.id)
            .metadata()
            .map(|m| m.len())
            .unwrap_or(0)
    }
}

pub fn load_log_history(rec: &mut RunRecord) {
    let rotated = run_log_rotated_path(&rec.info.id);
    let live = run_log_path(&rec.info.id);
    let system = run_system_log_path(&rec.info.id);
    let mut lines: Vec<(i64, LogStream, String)> = Vec::new();
    // We don't store timestamps in the files; use 0 and let seq order them.
    for (path, stream) in [
        (rotated, LogStream::Stdout),
        (live, LogStream::Stdout),
        (system, LogStream::System),
    ] {
        if let Ok(data) = std::fs::read_to_string(&path) {
            for line in data.lines() {
                if !line.is_empty() {
                    // Files written before pump-side redaction (and system
                    // logs) are scrubbed again when loaded into the buffer.
                    lines.push((0, stream, redact_secrets(line)));
                }
            }
        }
    }
    if lines.len() > LOG_BUFFER_CAP {
        lines = lines.split_off(lines.len() - LOG_BUFFER_CAP);
    }
    for (_, stream, text) in lines {
        // Avoid writing system lines back to disk while loading.
        let seq = rec.next_seq;
        rec.next_seq += 1;
        rec.buffer.push_back(LogLine {
            seq,
            stream,
            text,
            ts: rec.info.started_at,
        });
    }
}

pub fn prune_finished(inner: &mut Inner) {
    let mut finished: Vec<(i64, String)> = inner
        .runs
        .values()
        .filter(|rec| rec.info.status != RunStatus::Running)
        .map(|rec| {
            (
                rec.info.ended_at.unwrap_or(rec.info.started_at),
                rec.info.id.clone(),
            )
        })
        .collect();
    if finished.len() <= FINISHED_CAP {
        return;
    }
    finished.sort_by_key(|(ended, _)| *ended);
    let extra = finished.len() - FINISHED_CAP;
    for (_, id) in finished.into_iter().take(extra) {
        inner.runs.remove(&id);
    }
}

pub fn collect_cleanup_state(inner: &Inner) -> (Vec<String>, Vec<FinishedLog>) {
    let running: Vec<String> = inner
        .runs
        .values()
        .filter(|rec| rec.info.status == RunStatus::Running)
        .map(|rec| rec.info.id.clone())
        .collect();
    let finished = inner
        .runs
        .values()
        .filter(|rec| rec.info.status != RunStatus::Running)
        .map(|rec| FinishedLog {
            run_id: rec.info.id.clone(),
            // Include the plugin source: a Python `dev` and a Node `dev` on
            // the same app are different runs and keep separate retention
            // buckets.
            part_key: format!(
                "{}::{}::{}",
                rec.info.part_id,
                rec.info.source.map(|source| source.key()).unwrap_or("legacy"),
                rec.info.script
            ),
            ended_at_ms: rec.info.ended_at.unwrap_or(rec.info.started_at),
        })
        .collect();
    (running, finished)
}
