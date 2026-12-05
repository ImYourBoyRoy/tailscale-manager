// ./src-tauri/src/debug_logger.rs
/*
 * Debug Logger Module for Tailscale Manager
 * Manages an in-memory ring-buffer of log entries (queries, stdout, stderr, warnings, errors)
 * and emits real-time events to the Tauri frontend and MCP subscribers.
 */

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LogLevel {
    Debug,
    Info,
    Query,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub level: LogLevel,
    pub source: String,
    pub message: String,
    pub details: Option<String>,
}

#[derive(Clone)]
pub struct DebugLogger {
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
    max_capacity: usize,
}

impl DebugLogger {
    pub fn new(max_capacity: usize) -> Self {
        Self {
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(max_capacity))),
            max_capacity,
        }
    }

    pub fn log(&self, app: Option<&AppHandle>, level: LogLevel, source: &str, message: &str, details: Option<String>) -> LogEntry {
        let entry = LogEntry {
            id: format!("{}-{}", Utc::now().timestamp_nanos_opt().unwrap_or(0), rand_id()),
            timestamp: Utc::now(),
            level,
            source: source.to_string(),
            message: message.to_string(),
            details,
        };

        {
            let mut logs = self.logs.lock();
            if logs.len() >= self.max_capacity {
                logs.pop_front();
            }
            logs.push_back(entry.clone());
        }

        if let Some(app_handle) = app {
            let _ = app_handle.emit("debug-log-event", &entry);
        }

        entry
    }

    pub fn get_logs(&self) -> Vec<LogEntry> {
        let logs = self.logs.lock();
        logs.iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        let mut logs = self.logs.lock();
        logs.clear();
    }
}

fn rand_id() -> u16 {
    (Utc::now().timestamp_subsec_nanos() % 10000) as u16
}
