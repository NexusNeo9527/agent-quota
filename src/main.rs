#![windows_subsystem = "windows"]

mod agents;
mod http;
mod model;
mod ui;

use model::{AgentStatus, MetricKind};
use serde_json::{Value, json};
use std::{env, fs, path::{Path, PathBuf}};

fn window_position_path() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("AgentQuota").join("window-position.json"))
}

pub(crate) fn read_window_position() -> Option<(i32, i32)> {
    let path = window_position_path()?;
    let content = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&content).ok()?;
    if value.get("version")?.as_i64() != Some(3) {
        return None;
    }
    let x = value.get("x")?.as_i64()? as i32;
    let y = value.get("y")?.as_i64()? as i32;
    ((-32_000..=32_000).contains(&x) && (-32_000..=32_000).contains(&y)).then_some((x, y))
}

pub(crate) fn save_window_position(x: i32, y: i32) {
    let Some(path) = window_position_path() else {
        return;
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if fs::create_dir_all(parent).is_ok() {
        let payload = json!({ "version": 3, "x": x, "y": y });
        let _ = fs::write(path, payload.to_string());
    }
}

fn run_probe_cli() {
    let reports = agents::collect_all();
    let serialized: Vec<Value> = reports
        .iter()
        .map(|r| {
            let status_text = match &r.status {
                AgentStatus::Ok => "ok".to_string(),
                AgentStatus::Warning(msg) => format!("warning: {msg}"),
                AgentStatus::Unavailable(msg) => format!("unavailable: {msg}"),
            };
            let metrics: Vec<Value> = r
                .metrics
                .iter()
                .map(|m| match &m.kind {
                    MetricKind::Percentage {
                        remaining_percent,
                        used_percent,
                        reset_label,
                    } => json!({
                        "label": m.label,
                        "type": "percentage",
                        "remaining_percent": remaining_percent,
                        "used_percent": used_percent,
                        "reset_label": reset_label,
                    }),
                    MetricKind::Balance { formatted, detail } => json!({
                        "label": m.label,
                        "type": "balance",
                        "value": formatted,
                        "detail": detail,
                    }),
                    MetricKind::Unlimited { detail } => json!({
                        "label": m.label,
                        "type": "unlimited",
                        "detail": detail,
                    }),
                    MetricKind::Info { value, detail } => json!({
                        "label": m.label,
                        "type": "info",
                        "value": value,
                        "detail": detail,
                    }),
                })
                .collect();

            json!({
                "agent": r.kind.display_name(),
                "tier": r.tier.badge_text(),
                "status": status_text,
                "source": r.source_hint,
                "headline": r.headline,
                "subcaption": r.subcaption,
                "metrics": metrics,
            })
        })
        .collect();

    println!(
        "{}",
        serde_json::to_string_pretty(&serialized).unwrap_or_else(|_| "[]".into())
    );
}

fn main() {
    if env::args().any(|arg| arg == "--probe") {
        run_probe_cli();
        return;
    }

    ui::run();
}
