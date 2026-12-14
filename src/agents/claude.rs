use crate::{
    http::get_json,
    model::{
        AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric,
        countdown, parse_timestamp, remaining_from_used, unix_now,
    },
};
use serde_json::Value;
use std::{env, fs, path::PathBuf};

fn claude_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".claude"))
        .filter(|p| p.exists())
}

pub fn probe() -> Option<AgentQuotaReport> {
    let dir = claude_dir()?;
    let cred_path = dir.join(".credentials.json");
    let claude_json_path = dir.join(".claude.json");
    let settings_path = dir.join("settings.json");

    if !cred_path.is_file() && !claude_json_path.is_file() && !settings_path.is_file() {
        return None;
    }

    let creds: Option<Value> = fs::read_to_string(&cred_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let settings: Option<Value> = fs::read_to_string(&settings_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    let oauth = creds.as_ref().and_then(|v| v.get("claudeAiOauth"));

    if let Some(oauth_obj) = oauth {
        let tier = classify_claude_tier(oauth_obj);
        let access_token = oauth_obj
            .get("accessToken")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let expires_at_ms = oauth_obj
            .get("expiresAt")
            .and_then(Value::as_i64)
            .unwrap_or(0);

        if expires_at_ms > 0 && unix_now() * 1000 >= expires_at_ms {
            return Some(AgentQuotaReport {
                kind: AgentKind::Claude,
                tier,
                status: AgentStatus::Warning("OAuth 令牌已过期，请在 Claude Code 重新登录".into()),
                source_hint: "本地凭据".into(),
                captured_at: Some(unix_now()),
                headline: "已过期".into(),
                subcaption: "OAuth 令牌已过期".into(),
                primary_percent: None,
                metrics: vec![QuotaMetric {
                    label: "登录状态".into(),
                    kind: MetricKind::Info {
                        value: "令牌已过期".into(),
                        detail: "请运行 claude 重新登录后刷新".into(),
                    },
                }],
            });
        }

        if !access_token.trim().is_empty() {
            match query_oauth_usage(access_token, tier) {
                Ok(report) => return Some(report),
                Err(err) => {
                    let is_auth_err = err.contains("401") || err.contains("403");
                    return Some(AgentQuotaReport {
                        kind: AgentKind::Claude,
                        tier,
                        status: AgentStatus::Warning(if is_auth_err {
                            "OAuth 令牌已失效，请在 Claude Code 重新登录".into()
                        } else {
                            err.clone()
                        }),
                        source_hint: "OAuth 接口".into(),
                        captured_at: Some(unix_now()),
                        headline: if is_auth_err { "已过期".into() } else { "查询失败".into() },
                        subcaption: if is_auth_err {
                            "OAuth 令牌已失效".into()
                        } else {
                            err
                        },
                        primary_percent: None,
                        metrics: Vec::new(),
                    });
                }
            }
        }
    }

    // Fallback: API key mode from settings.json -> env or process environment.
    let api_configured = settings
        .as_ref()
        .and_then(|s| s.get("env"))
        .is_some_and(|env_obj| {
            env_obj
                .get("ANTHROPIC_API_KEY")
                .or_else(|| env_obj.get("ANTHROPIC_AUTH_TOKEN"))
                .and_then(Value::as_str)
                .is_some_and(|v| !v.trim().is_empty())
        })
        || env::var("ANTHROPIC_API_KEY").is_ok_and(|v| !v.trim().is_empty());

    if api_configured {
        let base_host = settings
            .as_ref()
            .and_then(|s| s.pointer("/env/ANTHROPIC_BASE_URL"))
            .and_then(Value::as_str)
            .and_then(|url| {
                url.trim()
                    .strip_prefix("https://")
                    .or_else(|| url.trim().strip_prefix("http://"))
                    .map(|rest| rest.split('/').next().unwrap_or(rest).to_owned())
            })
            .unwrap_or_else(|| "api.anthropic.com".into());

        return Some(AgentQuotaReport {
            kind: AgentKind::Claude,
            tier: MembershipTier::ApiPayAsYouGo,
            status: AgentStatus::Ok,
            source_hint: base_host.clone(),
            captured_at: Some(unix_now()),
            headline: "按量计费".into(),
            subcaption: format!("API 模式 · {base_host}"),
            primary_percent: None,
            metrics: vec![QuotaMetric {
                label: "接口端点".into(),
                kind: MetricKind::Info {
                    value: "按量计费".into(),
                    detail: base_host,
                },
            }],
        });
    }

    Some(AgentQuotaReport {
        kind: AgentKind::Claude,
        tier: MembershipTier::Unknown,
        status: AgentStatus::Unavailable("未检测到有效 Claude 登录凭据".into()),
        source_hint: "本地配置".into(),
        captured_at: None,
        headline: "未登录".into(),
        subcaption: "未找到可用 OAuth 或 API Key".into(),
        primary_percent: None,
        metrics: Vec::new(),
    })
}

pub fn classify_claude_tier(oauth: &Value) -> MembershipTier {
    let rate_limit_tier = oauth
        .get("rateLimitTier")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let subscription_type = oauth
        .get("subscriptionType")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();

    if rate_limit_tier.contains("20x") {
        return MembershipTier::Max20x;
    }
    if rate_limit_tier.contains("5x") || subscription_type == "max" {
        return MembershipTier::Max5x;
    }

    match subscription_type.as_str() {
        "pro" => MembershipTier::Pro,
        "team" => MembershipTier::Team,
        "enterprise" => MembershipTier::Enterprise,
        "free" => MembershipTier::Free,
        _ => MembershipTier::Unknown,
    }
}

fn query_oauth_usage(access_token: &str, tier: MembershipTier) -> Result<AgentQuotaReport, String> {
    let auth_header = format!("Bearer {access_token}");
    let headers = [
        ("Authorization", auth_header.as_str()),
        ("anthropic-beta", "oauth-2025-04-20"),
        ("User-Agent", "claude-code/2.1.0"),
        ("Accept", "application/json"),
    ];

    let (status, json) = get_json("api.anthropic.com", "/api/oauth/usage", &headers)?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }

    parse_oauth_usage(&json, tier)
}

pub fn parse_oauth_usage(json: &Value, tier: MembershipTier) -> Result<AgentQuotaReport, String> {
    let mut metrics = Vec::new();
    let mut primary_percent = None;
    let mut subcaption = String::new();

    let windows = [
        ("five_hour", "5 小时额度"),
        ("seven_day", "7 天额度"),
        ("seven_day_opus", "Opus 7 天"),
        ("seven_day_sonnet", "Sonnet 7 天"),
    ];

    for (key, label) in windows {
        let Some(win) = json.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(used) = win.get("utilization").and_then(Value::as_f64) else {
            continue;
        };
        let remaining = remaining_from_used(used);
        let resets_at = win
            .get("resets_at")
            .and_then(Value::as_str)
            .and_then(parse_timestamp)
            .unwrap_or(0);

        if primary_percent.is_none() {
            primary_percent = Some(remaining);
            subcaption = label.into();
        }

        metrics.push(QuotaMetric {
            label: label.into(),
            kind: MetricKind::Percentage {
                remaining_percent: remaining,
                used_percent: used,
                reset_label: countdown(resets_at),
            },
        });
    }

    if let Some(extra) = json.get("extra_usage").filter(|v| !v.is_null()) {
        if extra.get("is_enabled").and_then(Value::as_bool) == Some(true) {
            let used_credits = extra
                .get("used_credits")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let monthly_limit = extra
                .get("monthly_limit")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let formatted = if monthly_limit > 0.0 {
                format!("${:.2} / ${:.2}", used_credits / 100.0, monthly_limit / 100.0)
            } else {
                format!("已用 ${:.2}", used_credits / 100.0)
            };
            metrics.push(QuotaMetric {
                label: "额外用量".into(),
                kind: MetricKind::Balance {
                    formatted,
                    detail: "按量扩展额度".into(),
                },
            });
        }
    }

    if metrics.is_empty() {
        return Err("Claude 接口未返回额度数据".into());
    }

    let headline = primary_percent
        .map(|p| format!("{}%", p.round() as i32))
        .unwrap_or_else(|| "正常".into());

    Ok(AgentQuotaReport {
        kind: AgentKind::Claude,
        tier,
        status: AgentStatus::Ok,
        source_hint: "实时接口".into(),
        captured_at: Some(unix_now()),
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
    fn classifies_claude_tiers() {
        assert_eq!(
            classify_claude_tier(&serde_json::json!({
                "subscriptionType": "pro",
                "rateLimitTier": "default_claude_ai"
            })),
            MembershipTier::Pro
        );
        assert_eq!(
            classify_claude_tier(&serde_json::json!({
                "subscriptionType": "max",
                "rateLimitTier": "default_claude_max_5x"
            })),
            MembershipTier::Max5x
        );
        assert_eq!(
            classify_claude_tier(&serde_json::json!({
                "subscriptionType": "max",
                "rateLimitTier": "default_claude_max_20x"
            })),
            MembershipTier::Max20x
        );
    }

    #[test]
    fn parses_claude_usage_windows() {
        let payload = serde_json::json!({
            "five_hour": { "utilization": 18.0, "resets_at": "2026-12-14T15:00:00Z" },
            "seven_day": { "utilization": 42.0, "resets_at": "2026-12-20T00:00:00Z" },
            "seven_day_opus": null,
            "seven_day_sonnet": { "utilization": 12.5, "resets_at": "2026-12-20T00:00:00Z" },
            "extra_usage": { "is_enabled": true, "used_credits": 250.0, "monthly_limit": 2000.0 }
        });

        let report = parse_oauth_usage(&payload, MembershipTier::Max5x).unwrap();
        assert_eq!(report.tier, MembershipTier::Max5x);
        assert_eq!(report.headline, "82%");
        assert_eq!(report.metrics.len(), 4);
        assert_eq!(report.metrics[0].label, "5 小时额度");
        assert_eq!(report.metrics[1].label, "7 天额度");
        assert_eq!(report.metrics[2].label, "Sonnet 7 天");
        assert_eq!(report.metrics[3].label, "额外用量");
    }
}
