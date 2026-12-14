use crate::{
    http::get_json,
    model::{
        AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric,
        countdown, freshness, jwt_payload_json, parse_timestamp, remaining_from_used, unix_now,
        window_label_minutes, window_label_seconds,
    },
};
use serde_json::Value;
use std::{
    cmp::Reverse,
    env,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_FILES: usize = 30;
const MAX_TAIL_BYTES: u64 = 512_000;

fn codex_home() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("CODEX_HOME") {
        let p = PathBuf::from(dir);
        if p.exists() {
            return Some(p);
        }
    }
    env::var_os("USERPROFILE")
        .map(|v| PathBuf::from(v).join(".codex"))
        .filter(|p| p.exists())
}

pub fn probe() -> Option<AgentQuotaReport> {
    let home = codex_home()?;
    let auth_path = home.join("auth.json");
    let sessions_dir = home.join("sessions");

    if !auth_path.is_file() && !sessions_dir.is_dir() {
        return None;
    }

    let auth_json: Option<Value> = fs::read_to_string(&auth_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    let mut tier = auth_json
        .as_ref()
        .map(tier_from_auth_json)
        .unwrap_or(MembershipTier::Unknown);

    if tier == MembershipTier::Unknown && env::var("OPENAI_API_KEY").is_ok_and(|k| !k.trim().is_empty()) {
        tier = MembershipTier::ApiPayAsYouGo;
    }

    if tier == MembershipTier::ApiPayAsYouGo {
        return Some(AgentQuotaReport {
            kind: AgentKind::Codex,
            tier,
            status: AgentStatus::Ok,
            source_hint: "API Key".into(),
            captured_at: Some(unix_now()),
            headline: "按量计费".into(),
            subcaption: "OpenAI API Key 模式".into(),
            primary_percent: None,
            metrics: vec![QuotaMetric {
                label: "计费方式".into(),
                kind: MetricKind::Info {
                    value: "按量计费".into(),
                    detail: "已配置 OPENAI_API_KEY，不使用订阅额度窗口".into(),
                },
            }],
        });
    }

    // Subscription modes: query live ChatGPT Codex usage endpoint first.
    if let Some(auth) = auth_json.as_ref() {
        if let Some(access_token) = auth.pointer("/tokens/access_token").and_then(Value::as_str) {
            if !access_token.trim().is_empty() {
                let account_id = auth
                    .pointer("/tokens/account_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty());

                match query_live_usage(access_token, account_id, tier) {
                    Ok(report) => return Some(report),
                    Err(live_err) => {
                        if let Ok(mut fallback) = read_local_snapshot(&sessions_dir) {
                            if fallback.tier == MembershipTier::Unknown {
                                fallback.tier = tier;
                            }
                            fallback.source_hint = format!("本地快照 · {}", freshness(fallback.captured_at));
                            fallback.status = AgentStatus::Warning(format!(
                                "实时接口未成功 ({live_err})，已回退至本地快照"
                            ));
                            return Some(fallback);
                        }
                        return Some(AgentQuotaReport {
                            kind: AgentKind::Codex,
                            tier,
                            status: AgentStatus::Warning(live_err.clone()),
                            source_hint: "wham/usage".into(),
                            captured_at: Some(unix_now()),
                            headline: "查询失败".into(),
                            subcaption: live_err,
                            primary_percent: None,
                            metrics: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    match read_local_snapshot(&sessions_dir) {
        Ok(mut report) => {
            if report.tier == MembershipTier::Unknown {
                report.tier = tier;
            }
            Some(report)
        }
        Err(err) => Some(AgentQuotaReport {
            kind: AgentKind::Codex,
            tier,
            status: AgentStatus::Unavailable(err.clone()),
            source_hint: "本地会话".into(),
            captured_at: None,
            headline: "待同步".into(),
            subcaption: err,
            primary_percent: None,
            metrics: Vec::new(),
        }),
    }
}

pub fn tier_from_auth_json(auth: &Value) -> MembershipTier {
    let auth_mode = auth
        .get("auth_mode")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let access_token = auth
        .pointer("/tokens/access_token")
        .and_then(Value::as_str)
        .unwrap_or_default();

    if auth_mode.eq_ignore_ascii_case("api_key")
        || (access_token.trim().is_empty()
            && auth
                .get("OPENAI_API_KEY")
                .and_then(Value::as_str)
                .is_some_and(|k| !k.trim().is_empty()))
    {
        return MembershipTier::ApiPayAsYouGo;
    }

    for token_path in ["/tokens/id_token", "/tokens/access_token"] {
        if let Some(jwt) = auth.pointer(token_path).and_then(Value::as_str) {
            if let Some(payload) = jwt_payload_json(jwt) {
                if let Some(plan) = payload
                    .pointer("/https:~1~1api.openai.com~1auth/chatgpt_plan_type")
                    .and_then(Value::as_str)
                {
                    let mapped = MembershipTier::from_plan_str(plan);
                    if mapped != MembershipTier::Unknown {
                        return mapped;
                    }
                }
            }
        }
    }

    MembershipTier::Unknown
}

fn query_live_usage(
    access_token: &str,
    account_id: Option<&str>,
    fallback_tier: MembershipTier,
) -> Result<AgentQuotaReport, String> {
    let auth_header = format!("Bearer {access_token}");
    let mut headers = vec![
        ("Authorization", auth_header.as_str()),
        ("User-Agent", "codex-cli"),
        ("Accept", "application/json"),
    ];
    if let Some(acc) = account_id {
        headers.push(("ChatGPT-Account-Id", acc));
    }

    let (status, json) = get_json("chatgpt.com", "/backend-api/wham/usage", &headers)?;
    if status == 401 || status == 403 {
        return Err(format!("认证失效 (HTTP {status})"));
    }
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }

    parse_wham_usage(&json, fallback_tier)
}

pub fn parse_wham_usage(
    json: &Value,
    fallback_tier: MembershipTier,
) -> Result<AgentQuotaReport, String> {
    let tier = json
        .get("plan_type")
        .and_then(Value::as_str)
        .map(MembershipTier::from_plan_str)
        .filter(|t| *t != MembershipTier::Unknown)
        .unwrap_or(fallback_tier);

    let mut metrics = Vec::new();
    let mut primary_percent = None;
    let mut subcaption = String::new();

    if let Some(rate_limit) = json.get("rate_limit").filter(|v| !v.is_null()) {
        for (key, fallback_title) in [
            ("primary_window", "主要额度"),
            ("secondary_window", "次级额度"),
        ] {
            if let Some(win) = rate_limit.get(key).filter(|v| !v.is_null()) {
                let used = win
                    .get("used_percent")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let remaining = remaining_from_used(used);
                let window_secs = win
                    .get("limit_window_seconds")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let reset_at = win.get("reset_at").and_then(Value::as_i64).unwrap_or(0);
                let label = if window_secs > 0 {
                    window_label_seconds(window_secs)
                } else {
                    fallback_title.into()
                };
                if primary_percent.is_none() {
                    primary_percent = Some(remaining);
                    subcaption = label.clone();
                }
                metrics.push(QuotaMetric {
                    label,
                    kind: MetricKind::Percentage {
                        remaining_percent: remaining,
                        used_percent: used,
                        reset_label: countdown(reset_at),
                    },
                });
            }
        }
    }

    // Code review window for Plus/Pro/Team plans when present.
    if let Some(review_win) = json
        .pointer("/code_review_rate_limit/primary_window")
        .filter(|v| !v.is_null())
    {
        let used = review_win
            .get("used_percent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let remaining = remaining_from_used(used);
        let reset_at = review_win
            .get("reset_at")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        metrics.push(QuotaMetric {
            label: "代码审查".into(),
            kind: MetricKind::Percentage {
                remaining_percent: remaining,
                used_percent: used,
                reset_label: countdown(reset_at),
            },
        });
    }

    if let Some(credits) = json.get("credits").filter(|v| !v.is_null()) {
        let unlimited = credits
            .get("unlimited")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_credits = credits
            .get("has_credits")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if unlimited {
            metrics.push(QuotaMetric {
                label: "额外额度".into(),
                kind: MetricKind::Unlimited {
                    detail: "无限制 Credits".into(),
                },
            });
        } else if has_credits {
            let balance = credits
                .get("balance")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_f64().map(|n| format!("{n:.2}")))
                })
                .unwrap_or_else(|| "可用".into());
            metrics.push(QuotaMetric {
                label: "额外额度".into(),
                kind: MetricKind::Balance {
                    formatted: balance,
                    detail: "Credits 余额".into(),
                },
            });
        }
    }

    if metrics.is_empty() {
        return Err("Codex 接口未返回额度窗口".into());
    }

    let limit_reached = json
        .pointer("/rate_limit/limit_reached")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let status = if limit_reached {
        AgentStatus::Warning("已达到当前周期额度上限".into())
    } else {
        AgentStatus::Ok
    };

    let headline = primary_percent
        .map(|p| format!("{}%", p.round() as i32))
        .unwrap_or_else(|| "正常".into());

    Ok(AgentQuotaReport {
        kind: AgentKind::Codex,
        tier,
        status,
        source_hint: "实时接口".into(),
        captured_at: Some(unix_now()),
        headline,
        subcaption,
        primary_percent,
        metrics,
    })
}

fn collect_session_files(directory: &Path, result: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_session_files(&path, result);
        } else if path.extension().and_then(|v| v.to_str()) == Some("jsonl") {
            if let Ok(metadata) = entry.metadata() {
                result.push((metadata.modified().unwrap_or(UNIX_EPOCH), path));
            }
        }
    }
}

fn read_tail(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let length = size.min(MAX_TAIL_BYTES);
    file.seek(SeekFrom::Start(size - length))?;
    let mut bytes = Vec::with_capacity(length as usize);
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn read_local_snapshot(sessions_dir: &Path) -> Result<AgentQuotaReport, String> {
    if !sessions_dir.is_dir() {
        return Err("未找到 Codex 会话目录".into());
    }
    let mut found = Vec::new();
    collect_session_files(sessions_dir, &mut found);
    found.sort_by_key(|(modified, _)| Reverse(*modified));

    let mut latest: Option<AgentQuotaReport> = None;
    for (_, path) in found.into_iter().take(MAX_FILES) {
        let Ok(content) = read_tail(&path) else {
            continue;
        };
        for line in content.lines().rev() {
            if !line.contains("\"rate_limits\"") {
                continue;
            }
            if let Some(report) = parse_session_rate_limits_line(line) {
                let newer = latest
                    .as_ref()
                    .is_none_or(|cur| report.captured_at > cur.captured_at);
                if newer {
                    latest = Some(report);
                }
                break;
            }
        }
    }

    latest.ok_or_else(|| "尚未在本地会话中找到 Codex 额度快照".into())
}

pub fn parse_session_rate_limits_line(line: &str) -> Option<AgentQuotaReport> {
    let record: Value = serde_json::from_str(line).ok()?;
    let limits = record.pointer("/payload/rate_limits")?;
    if limits.is_null() {
        return None;
    }

    let mut metrics = Vec::new();
    let mut primary_percent = None;
    let mut subcaption = String::new();

    for key in ["primary", "secondary"] {
        let Some(window) = limits.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        let used = window
            .get("used_percent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let remaining = remaining_from_used(used);
        let window_minutes = window
            .get("window_minutes")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let resets_at = window.get("resets_at").and_then(Value::as_i64).unwrap_or(0);
        let label = window_label_minutes(window_minutes);
        if primary_percent.is_none() {
            primary_percent = Some(remaining);
            subcaption = label.clone();
        }
        metrics.push(QuotaMetric {
            label,
            kind: MetricKind::Percentage {
                remaining_percent: remaining,
                used_percent: used,
                reset_label: countdown(resets_at),
            },
        });
    }

    if metrics.is_empty() {
        return None;
    }

    let captured_at = record
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_timestamp)
        .unwrap_or_else(unix_now);
    let tier = limits
        .get("plan_type")
        .and_then(Value::as_str)
        .map(MembershipTier::from_plan_str)
        .unwrap_or(MembershipTier::Unknown);
    let reached = limits
        .get("rate_limit_reached_type")
        .is_some_and(|v| !v.is_null());

    let headline = primary_percent
        .map(|p| format!("{}%", p.round() as i32))
        .unwrap_or_else(|| "正常".into());

    Some(AgentQuotaReport {
        kind: AgentKind::Codex,
        tier,
        status: if reached {
            AgentStatus::Warning("本地快照显示已达额度限制".into())
        } else {
            AgentStatus::Ok
        },
        source_hint: format!("本地快照 · {}", freshness(Some(captured_at))),
        captured_at: Some(captured_at),
        headline,
        subcaption,
        primary_percent,
        metrics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_live_free_tier_usage() {
        let payload = serde_json::json!({
            "plan_type": "free",
            "rate_limit": {
                "allowed": true,
                "limit_reached": false,
                "primary_window": {
                    "used_percent": 58,
                    "limit_window_seconds": 2592000,
                    "reset_at": 1798096653
                },
                "secondary_window": null
            },
            "credits": { "has_credits": false, "unlimited": false, "balance": null }
        });

        let report = parse_wham_usage(&payload, MembershipTier::Unknown).unwrap();
        assert_eq!(report.tier, MembershipTier::Free);
        assert_eq!(report.headline, "42%");
        assert_eq!(report.subcaption, "30 天额度");
        assert_eq!(report.metrics.len(), 1);
    }

    #[test]
    fn parses_live_plus_tier_dual_windows() {
        let payload = serde_json::json!({
            "plan_type": "plus",
            "rate_limit": {
                "allowed": true,
                "limit_reached": false,
                "primary_window": {
                    "used_percent": 20,
                    "limit_window_seconds": 18000,
                    "reset_at": 1798096653
                },
                "secondary_window": {
                    "used_percent": 35,
                    "limit_window_seconds": 604800,
                    "reset_at": 1798500000
                }
            },
            "code_review_rate_limit": {
                "primary_window": {
                    "used_percent": 10,
                    "limit_window_seconds": 604800,
                    "reset_at": 1798500000
                }
            },
            "credits": { "has_credits": true, "unlimited": false, "balance": "12.50" }
        });

        let report = parse_wham_usage(&payload, MembershipTier::Unknown).unwrap();
        assert_eq!(report.tier, MembershipTier::Plus);
        assert_eq!(report.headline, "80%");
        assert_eq!(report.metrics.len(), 4);
        assert_eq!(report.metrics[0].label, "5 小时额度");
        assert_eq!(report.metrics[1].label, "7 天额度");
        assert_eq!(report.metrics[2].label, "代码审查");
        assert_eq!(report.metrics[3].label, "额外额度");
    }

    #[test]
    fn parses_session_jsonl_fallback() {
        let line = r#"{"timestamp":"2026-12-13T13:18:15Z","payload":{"rate_limits":{"plan_type":"free","primary":{"used_percent":58.0,"window_minutes":43200,"resets_at":1798096653},"secondary":null,"rate_limit_reached_type":null}}}"#;
        let report = parse_session_rate_limits_line(line).unwrap();
        assert_eq!(report.tier, MembershipTier::Free);
        assert_eq!(report.headline, "42%");
        assert_eq!(report.metrics[0].label, "30 天额度");
    }

    #[test]
    fn detects_api_key_mode_from_auth_json() {
        let auth = serde_json::json!({
            "auth_mode": "api_key",
            "OPENAI_API_KEY": "sk-test"
        });
        assert_eq!(tier_from_auth_json(&auth), MembershipTier::ApiPayAsYouGo);
    }
}
