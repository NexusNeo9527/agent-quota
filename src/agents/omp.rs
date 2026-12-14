use crate::{
    model::{
        AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric,
        countdown, remaining_from_used, unix_now,
    },
    sqlite_read::{SqlValue, read_table_rows},
};
use std::{collections::HashMap, env, fs, path::PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct OmpQuotaWindow {
    pub limit_id: String,
    pub label: String,
    pub used_percent: f64,
    pub remaining_percent: f64,
    pub resets_at: i64,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OmpQuotaSnapshot {
    pub provider: String,
    pub recorded_at_secs: i64,
    pub windows: Vec<OmpQuotaWindow>,
}

pub fn probe() -> Option<AgentQuotaReport> {
    let omp_dir = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".omp").join("agent"))
        .filter(|p| p.exists());
    let omp_exe = env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("omp").join("omp.exe"))
        .filter(|p| p.is_file());
    let pi_dir = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".pi").join("agent"))
        .filter(|p| p.exists());

    if omp_dir.is_none() && omp_exe.is_none() && pi_dir.is_none() {
        return None;
    }

    let config_raw = omp_dir
        .as_ref()
        .and_then(|d| fs::read_to_string(d.join("config.yml")).ok());
    let default_model = config_raw.as_deref().and_then(parse_omp_default_model);
    let preferred_provider = default_model
        .as_deref()
        .and_then(|m| m.split_once('/').map(|(p, _)| p));

    let snapshot = omp_dir
        .as_ref()
        .map(|d| d.join("agent.db"))
        .filter(|p| p.is_file())
        .and_then(|db| read_table_rows(&db, "usage_history").ok())
        .and_then(|rows| parse_usage_history_rows(&rows, preferred_provider));

    if let Some(snap) = snapshot {
        let tier = if snap.provider.eq_ignore_ascii_case("opencode-go")
            || default_model
                .as_deref()
                .is_some_and(|m| m.starts_with("opencode-go/"))
        {
            MembershipTier::Go
        } else {
            MembershipTier::ApiPayAsYouGo
        };

        let primary_percent = snap.windows.first().map(|w| w.remaining_percent);
        let headline = primary_percent
            .map(|p| format!("{}%", p.round() as i32))
            .unwrap_or_else(|| "正常".into());

        let limit_reached = snap.windows.iter().any(|w| {
            w.used_percent >= 100.0
                || w.status.eq_ignore_ascii_case("exhausted")
                || w.status.eq_ignore_ascii_case("limited")
                || w.status.eq_ignore_ascii_case("blocked")
        });
        let status = if limit_reached {
            AgentStatus::Alert("已达额度上限".into())
        } else {
            AgentStatus::Ok
        };

        let mut metrics: Vec<QuotaMetric> = snap
            .windows
            .iter()
            .map(|w| QuotaMetric {
                label: w.label.clone(),
                kind: MetricKind::Percentage {
                    remaining_percent: w.remaining_percent,
                    used_percent: w.used_percent,
                    reset_label: countdown(w.resets_at),
                },
            })
            .collect();

        if let Some(model) = default_model {
            metrics.push(QuotaMetric {
                label: "模型".into(),
                kind: MetricKind::Info {
                    value: model,
                    detail: String::new(),
                },
            });
        }

        return Some(AgentQuotaReport {
            kind: AgentKind::Omp,
            tier,
            status,
            captured_at: Some(snap.recorded_at_secs),
            headline,
            primary_percent,
            metrics,
        });
    }

    let (tier, headline, metrics) = match default_model {
        Some(model) => {
            let t = if model.starts_with("opencode-go/") {
                MembershipTier::Go
            } else {
                MembershipTier::ApiPayAsYouGo
            };
            (
                t,
                "已配置".to_owned(),
                vec![QuotaMetric {
                    label: "模型".into(),
                    kind: MetricKind::Info {
                        value: model,
                        detail: String::new(),
                    },
                }],
            )
        }
        None => (MembershipTier::Local, "已安装".to_owned(), Vec::new()),
    };

    Some(AgentQuotaReport {
        kind: AgentKind::Omp,
        tier,
        status: AgentStatus::Ok,
        captured_at: Some(unix_now()),
        headline,
        primary_percent: None,
        metrics,
    })
}

fn to_epoch_secs(ts: i64) -> i64 {
    if ts > 10_000_000_000 { ts / 1000 } else { ts }
}

fn friendly_window_label(limit_id: &str, raw_label: &str) -> String {
    match limit_id.trim().to_ascii_lowercase().as_str() {
        "rolling-5h" | "five-hour" | "5h" => "5 小时额度".into(),
        "weekly" | "7d" => "7 天额度".into(),
        "monthly" | "30d" => "30 天额度".into(),
        _ if !raw_label.trim().is_empty() => raw_label.trim().to_owned(),
        _ => limit_id.trim().to_owned(),
    }
}

fn window_order_rank(limit_id: &str) -> u8 {
    match limit_id.trim().to_ascii_lowercase().as_str() {
        "rolling-5h" | "five-hour" | "5h" => 0,
        "weekly" | "7d" => 1,
        "monthly" | "30d" => 2,
        _ => 3,
    }
}

pub fn parse_usage_history_rows(
    rows: &[Vec<SqlValue>],
    preferred_provider: Option<&str>,
) -> Option<OmpQuotaSnapshot> {
    struct ParsedRow {
        recorded_at: i64,
        provider: String,
        limit_id: String,
        label: String,
        used_fraction: f64,
        status: String,
        resets_at: i64,
    }

    let mut parsed = Vec::new();
    for row in rows {
        // Ignore PII columns: 3 (account_key), 4 (email), 5 (account_id).
        let Some(recorded_at) = row.get(1).and_then(SqlValue::as_i64) else {
            continue;
        };
        let Some(provider) = row.get(2).and_then(SqlValue::as_str) else {
            continue;
        };
        let Some(limit_id) = row.get(6).and_then(SqlValue::as_str) else {
            continue;
        };
        let Some(used_fraction) = row.get(9).and_then(SqlValue::as_f64) else {
            continue;
        };
        let raw_label = row
            .get(7)
            .and_then(SqlValue::as_str)
            .or_else(|| row.get(8).and_then(SqlValue::as_str))
            .unwrap_or_default();
        let status = row
            .get(10)
            .and_then(SqlValue::as_str)
            .unwrap_or("ok")
            .to_owned();
        let resets_at = row.get(11).and_then(SqlValue::as_i64).unwrap_or(0);

        parsed.push(ParsedRow {
            recorded_at,
            provider: provider.to_owned(),
            limit_id: limit_id.to_owned(),
            label: friendly_window_label(limit_id, raw_label),
            used_fraction,
            status,
            resets_at: to_epoch_secs(resets_at),
        });
    }

    if parsed.is_empty() {
        return None;
    }

    let target_provider = preferred_provider
        .and_then(|pref| {
            parsed
                .iter()
                .any(|r| r.provider.eq_ignore_ascii_case(pref))
                .then(|| pref.to_owned())
        })
        .or_else(|| {
            parsed
                .iter()
                .max_by_key(|r| r.recorded_at)
                .map(|r| r.provider.clone())
        })?;

    let mut latest_recorded = 0i64;
    let mut latest_by_limit: HashMap<String, ParsedRow> = HashMap::new();

    for row in parsed {
        if !row.provider.eq_ignore_ascii_case(&target_provider) {
            continue;
        }
        latest_recorded = latest_recorded.max(row.recorded_at);
        let key = row.limit_id.to_ascii_lowercase();
        let replace = latest_by_limit
            .get(&key)
            .is_none_or(|cur| row.recorded_at >= cur.recorded_at);
        if replace {
            latest_by_limit.insert(key, row);
        }
    }

    let mut windows: Vec<OmpQuotaWindow> = latest_by_limit
        .into_values()
        .map(|r| {
            let used_percent = (r.used_fraction * 100.0).clamp(0.0, 100.0);
            let remaining_percent = remaining_from_used(used_percent);
            OmpQuotaWindow {
                limit_id: r.limit_id,
                label: r.label,
                used_percent,
                remaining_percent,
                resets_at: r.resets_at,
                status: r.status,
            }
        })
        .collect();

    if windows.is_empty() {
        return None;
    }

    windows.sort_by(|a, b| {
        window_order_rank(&a.limit_id)
            .cmp(&window_order_rank(&b.limit_id))
            .then_with(|| a.limit_id.cmp(&b.limit_id))
    });

    Some(OmpQuotaSnapshot {
        provider: target_provider,
        recorded_at_secs: to_epoch_secs(latest_recorded),
        windows,
    })
}

pub fn parse_omp_default_model(config_yml: &str) -> Option<String> {
    for line in config_yml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(idx) = trimmed.find("default:") {
            let after = &trimmed[idx + "default:".len()..];
            let candidate = after
                .split([',', '}', '#'])
                .next()
                .unwrap_or_default()
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            if !candidate.is_empty() && !candidate.starts_with('{') {
                return Some(candidate.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_omp_default_model() {
        let yml = r#"
shellPath: C:\Windows\system32\bash.exe
modelRoles: { vision: opencode-go/deepseek-v4.1-flash:low, plan: opencode-go/deepseek-v4.1-flash:auto, default: opencode-go/deepseek-v4.1-flash }
theme:
  dark: titanium
"#;
        assert_eq!(
            parse_omp_default_model(yml).as_deref(),
            Some("opencode-go/deepseek-v4.1-flash")
        );
    }

    #[test]
    fn parses_opencode_go_usage_history_windows() {
        let mk_row = |ts: i64, id: &str, label: &str, frac: f64, reset_ms: i64| {
            vec![
                SqlValue::Int(1),
                SqlValue::Int(ts),
                SqlValue::Text("opencode-go".into()),
                SqlValue::Null,
                SqlValue::Null,
                SqlValue::Null,
                SqlValue::Text(id.into()),
                SqlValue::Text(label.into()),
                SqlValue::Text(label.into()),
                SqlValue::Float(frac),
                SqlValue::Text("ok".into()),
                SqlValue::Int(reset_ms),
            ]
        };

        let rows = vec![
            mk_row(1_797_235_000_000, "rolling-5h", "5 Hour limit", 0.08, 1_797_245_353_000),
            mk_row(1_797_239_937_571, "monthly", "Monthly limit", 0.30, 1_798_783_635_000),
            mk_row(1_797_239_937_571, "weekly", "Weekly limit", 0.08, 1_797_811_200_000),
            mk_row(1_797_239_937_571, "rolling-5h", "5 Hour limit", 0.13, 1_797_245_353_000),
        ];

        let snap = parse_usage_history_rows(&rows, Some("opencode-go")).unwrap();
        assert_eq!(snap.provider, "opencode-go");
        assert_eq!(snap.recorded_at_secs, 1_797_239_937);
        assert_eq!(snap.windows.len(), 3);
        assert_eq!(snap.windows[0].label, "5 小时额度");
        assert!((snap.windows[0].remaining_percent - 87.0).abs() < 0.01);
        assert_eq!(snap.windows[0].resets_at, 1_797_245_353);
        assert_eq!(snap.windows[1].label, "7 天额度");
        assert!((snap.windows[1].remaining_percent - 92.0).abs() < 0.01);
        assert_eq!(snap.windows[2].label, "30 天额度");
        assert!((snap.windows[2].remaining_percent - 70.0).abs() < 0.01);
    }
}
