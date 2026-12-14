use crate::{
    http::post_json,
    model::{
        AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric,
        countdown, parse_timestamp, unix_now,
    },
};
use serde_json::Value;
use std::{env, fs, path::PathBuf};

pub fn probe() -> Option<AgentQuotaReport> {
    let gemini_dir = env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".gemini"));
    let oauth_path = gemini_dir
        .as_ref()
        .map(|d| d.join("oauth_creds.json"))
        .filter(|p| p.is_file());
    let settings_path = gemini_dir
        .as_ref()
        .map(|d| d.join("settings.json"))
        .filter(|p| p.is_file());
    let has_api_key = env::var("GEMINI_API_KEY").is_ok_and(|k| !k.trim().is_empty());

    // Avoid false positives when only ~/.gemini/antigravity exists.
    if oauth_path.is_none() && settings_path.is_none() && !has_api_key {
        return None;
    }

    if let Some(path) = oauth_path {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(creds) = serde_json::from_str::<Value>(&content) {
                let expiry = creds.get("expiry_date").and_then(Value::as_i64).unwrap_or(0);
                if expiry > 0 && unix_now() * 1000 >= expiry {
                    return Some(AgentQuotaReport {
                        kind: AgentKind::Gemini,
                        tier: MembershipTier::Unknown,
                        status: AgentStatus::Warning("Gemini CLI OAuth 令牌已过期".into()),
                        source_hint: "本地凭据".into(),
                        captured_at: Some(unix_now()),
                        headline: "已过期".into(),
                        subcaption: "OAuth 令牌已过期".into(),
                        primary_percent: None,
                        metrics: Vec::new(),
                    });
                }

                if let Some(token) = creds.get("access_token").and_then(Value::as_str) {
                    if !token.trim().is_empty() {
                        match query_gemini_cli_quota(token) {
                            Ok(report) => return Some(report),
                            Err(err) => {
                                return Some(AgentQuotaReport {
                                    kind: AgentKind::Gemini,
                                    tier: MembershipTier::Unknown,
                                    status: AgentStatus::Warning(err.clone()),
                                    source_hint: "Cloud Code".into(),
                                    captured_at: Some(unix_now()),
                                    headline: "查询失败".into(),
                                    subcaption: err,
                                    primary_percent: None,
                                    metrics: Vec::new(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    if has_api_key {
        return Some(AgentQuotaReport {
            kind: AgentKind::Gemini,
            tier: MembershipTier::ApiPayAsYouGo,
            status: AgentStatus::Ok,
            source_hint: "API Key".into(),
            captured_at: Some(unix_now()),
            headline: "按量计费".into(),
            subcaption: "已配置 GEMINI_API_KEY".into(),
            primary_percent: None,
            metrics: vec![QuotaMetric {
                label: "计费方式".into(),
                kind: MetricKind::Info {
                    value: "按量计费".into(),
                    detail: "Gemini API Key 模式".into(),
                },
            }],
        });
    }

    Some(AgentQuotaReport {
        kind: AgentKind::Gemini,
        tier: MembershipTier::Unknown,
        status: AgentStatus::Unavailable("未检测到 Gemini CLI 登录凭据".into()),
        source_hint: "本地配置".into(),
        captured_at: None,
        headline: "未登录".into(),
        subcaption: "请先运行 gemini 登录".into(),
        primary_percent: None,
        metrics: Vec::new(),
    })
}

fn query_gemini_cli_quota(access_token: &str) -> Result<AgentQuotaReport, String> {
    let auth = format!("Bearer {access_token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json"),
    ];

    let (_, load_resp) = post_json(
        "cloudcode-pa.googleapis.com",
        "/v1internal:loadCodeAssist",
        &headers,
        &serde_json::json!({
            "metadata": { "ideType": "IDE_UNSPECIFIED", "platform": "PLATFORM_UNSPECIFIED" }
        }),
    )?;

    let tier = classify_gemini_tier(&load_resp);
    let project_id = load_resp
        .get("cloudaicompanionProject")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let (status, quota_resp) = post_json(
        "cloudcode-pa.googleapis.com",
        "/v1internal:retrieveUserQuota",
        &headers,
        &serde_json::json!({ "project": project_id }),
    )?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }

    parse_gemini_quota(&quota_resp, tier)
}

pub fn classify_gemini_tier(load_resp: &Value) -> MembershipTier {
    let tier_id = load_resp
        .pointer("/currentTier/id")
        .or_else(|| load_resp.pointer("/paidTier/id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();

    if tier_id.contains("ultra") {
        MembershipTier::Ultra
    } else if tier_id.contains("pro") {
        MembershipTier::Pro
    } else if tier_id.contains("workspace") || tier_id.contains("standard") {
        MembershipTier::Workspace
    } else if tier_id.contains("free") {
        MembershipTier::Free
    } else {
        MembershipTier::Unknown
    }
}

pub fn parse_gemini_quota(
    quota_resp: &Value,
    tier: MembershipTier,
) -> Result<AgentQuotaReport, String> {
    let buckets = quota_resp
        .get("buckets")
        .and_then(Value::as_array)
        .ok_or_else(|| "Gemini CLI 未返回额度桶".to_string())?;

    let mut metrics = Vec::new();
    let mut primary_percent = None;
    let mut subcaption = String::new();

    for bucket in buckets.iter().take(4) {
        let Some(fraction) = bucket.get("remainingFraction").and_then(Value::as_f64) else {
            continue;
        };
        let remaining = (fraction * 100.0).clamp(0.0, 100.0);
        let used = (100.0 - remaining).clamp(0.0, 100.0);
        let model_id = bucket
            .get("modelId")
            .and_then(Value::as_str)
            .unwrap_or("Gemini 模型");
        let reset_ts = bucket
            .get("resetTime")
            .and_then(Value::as_str)
            .and_then(parse_timestamp)
            .unwrap_or(0);

        if primary_percent.is_none() {
            primary_percent = Some(remaining);
            subcaption = model_id.into();
        }
        metrics.push(QuotaMetric {
            label: model_id.into(),
            kind: MetricKind::Percentage {
                remaining_percent: remaining,
                used_percent: used,
                reset_label: countdown(reset_ts),
            },
        });
    }

    if metrics.is_empty() {
        return Err("Gemini CLI 额度列表为空".into());
    }

    let headline = primary_percent
        .map(|p| format!("{}%", p.round() as i32))
        .unwrap_or_else(|| "正常".into());

    Ok(AgentQuotaReport {
        kind: AgentKind::Gemini,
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
    fn parses_gemini_buckets() {
        let load = serde_json::json!({ "currentTier": { "id": "free-tier" } });
        let tier = classify_gemini_tier(&load);
        assert_eq!(tier, MembershipTier::Free);

        let quota = serde_json::json!({
            "buckets": [
                { "modelId": "gemini-2.5-pro", "remainingFraction": 0.75, "resetTime": "2026-12-15T00:00:00Z" }
            ]
        });
        let report = parse_gemini_quota(&quota, tier).unwrap();
        assert_eq!(report.headline, "75%");
        assert_eq!(report.metrics[0].label, "gemini-2.5-pro");
    }
}
