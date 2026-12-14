use crate::{
    http::get_json,
    model::{
        AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric,
        countdown, parse_timestamp, unix_now,
    },
};
use serde_json::Value;
use std::{env, fs, os::windows::process::CommandExt, path::PathBuf, process::Command};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn copilot_detected() -> bool {
    let user_copilot = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".copilot"))
        .is_some_and(|p| p.exists());
    let local_copilot = env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("github-copilot"))
        .is_some_and(|p| p.exists());
    let gh_hosts = env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("GitHub CLI").join("hosts.yml"))
        .is_some_and(|p| p.is_file());

    user_copilot || local_copilot || gh_hosts
}

fn find_github_token() -> Option<(String, &'static str)> {
    if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        for filename in ["apps.json", "hosts.json"] {
            let path = local.join("github-copilot").join(filename);
            if let Ok(content) = fs::read_to_string(&path) {
                if let Ok(json) = serde_json::from_str::<Value>(&content) {
                    if let Some(tok) = extract_oauth_token(&json) {
                        return Some((tok, "Copilot 本地凭据"));
                    }
                }
            }
        }
    }

    for var in ["GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(val) = env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some((trimmed.to_owned(), "环境变量"));
            }
        }
    }

    if let Ok(output) = Command::new("gh")
        .args(["auth", "token"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if output.status.success() {
            let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !token.is_empty() {
                return Some((token, "GitHub CLI"));
            }
        }
    }

    None
}

fn extract_oauth_token(json: &Value) -> Option<String> {
    let map = json.as_object()?;
    for val in map.values() {
        if let Some(tok) = val.get("oauth_token").and_then(Value::as_str) {
            if !tok.trim().is_empty() {
                return Some(tok.trim().to_owned());
            }
        }
    }
    None
}

pub fn probe() -> Option<AgentQuotaReport> {
    if !copilot_detected() {
        return None;
    }

    let Some((token, token_source)) = find_github_token() else {
        return Some(AgentQuotaReport {
            kind: AgentKind::Copilot,
            tier: MembershipTier::Unknown,
            status: AgentStatus::Unavailable("未找到 GitHub 登录令牌".into()),
            source_hint: "本地检测".into(),
            captured_at: None,
            headline: "未登录".into(),
            subcaption: "请通过 gh auth login 或 IDE 登录 GitHub".into(),
            primary_percent: None,
            metrics: Vec::new(),
        });
    };

    let auth_header = format!("token {token}");
    let headers = [
        ("Authorization", auth_header.as_str()),
        ("Accept", "application/json"),
        ("Editor-Version", "vscode/1.96.0"),
        ("User-Agent", "GitHubCopilotChat/0.24.0"),
    ];

    match get_json("api.github.com", "/copilot_internal/user", &headers) {
        Ok((status, json)) if (200..300).contains(&status) => {
            Some(parse_copilot_user(&json, token_source))
        }
        Ok((status, _)) => Some(AgentQuotaReport {
            kind: AgentKind::Copilot,
            tier: MembershipTier::Unknown,
            status: AgentStatus::Warning(format!("Copilot 查询失败 (HTTP {status})")),
            source_hint: token_source.into(),
            captured_at: Some(unix_now()),
            headline: "查询失败".into(),
            subcaption: format!("HTTP {status}"),
            primary_percent: None,
            metrics: Vec::new(),
        }),
        Err(err) => Some(AgentQuotaReport {
            kind: AgentKind::Copilot,
            tier: MembershipTier::Unknown,
            status: AgentStatus::Warning(err.clone()),
            source_hint: token_source.into(),
            captured_at: Some(unix_now()),
            headline: "网络异常".into(),
            subcaption: err,
            primary_percent: None,
            metrics: Vec::new(),
        }),
    }
}

pub fn classify_copilot_tier(json: &Value) -> MembershipTier {
    let sku = json
        .get("access_type_sku")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let plan = json
        .get("copilot_plan")
        .and_then(Value::as_str)
        .unwrap_or_default();

    if sku.eq_ignore_ascii_case("no_access") {
        return MembershipTier::NoSubscription;
    }

    let from_sku = MembershipTier::from_plan_str(sku);
    if from_sku != MembershipTier::Unknown {
        return from_sku;
    }

    MembershipTier::from_plan_str(plan)
}

pub fn parse_copilot_user(json: &Value, source_hint: &str) -> AgentQuotaReport {
    let tier = classify_copilot_tier(json);

    if tier == MembershipTier::NoSubscription {
        return AgentQuotaReport {
            kind: AgentKind::Copilot,
            tier,
            status: AgentStatus::Warning("GitHub 已登录，但当前账号未开通 Copilot 订阅".into()),
            source_hint: source_hint.into(),
            captured_at: Some(unix_now()),
            headline: "未订阅".into(),
            subcaption: "GitHub 已登录 · 无 Copilot 权限".into(),
            primary_percent: None,
            metrics: vec![QuotaMetric {
                label: "订阅状态".into(),
                kind: MetricKind::Info {
                    value: "未开通".into(),
                    detail: "当前 GitHub 账号未启用 Copilot 计划".into(),
                },
            }],
        };
    }

    let reset_date_ts = json
        .get("quota_reset_date")
        .and_then(Value::as_str)
        .and_then(parse_timestamp)
        .unwrap_or(0);
    let reset_text = if reset_date_ts > 0 {
        countdown(reset_date_ts)
    } else {
        json.get("quota_reset_date")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("重置日 {s}"))
            .unwrap_or_else(|| "按月重置".into())
    };

    let mut metrics = Vec::new();
    let mut primary_percent = None;
    let mut subcaption = String::new();

    if let Some(snapshots) = json.get("quota_snapshots").filter(|v| !v.is_null()) {
        for (key, label) in [
            ("premium_interactions", "高级请求"),
            ("chat", "对话额度"),
            ("completions", "代码补全"),
        ] {
            let Some(snap) = snapshots.get(key).filter(|v| !v.is_null()) else {
                continue;
            };
            let unlimited = snap
                .get("unlimited")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if unlimited {
                metrics.push(QuotaMetric {
                    label: label.into(),
                    kind: MetricKind::Unlimited {
                        detail: "当前会员无限制".into(),
                    },
                });
                continue;
            }

            let percent_remaining = snap
                .get("percent_remaining")
                .and_then(Value::as_f64)
                .or_else(|| {
                    let rem = snap.get("remaining").and_then(Value::as_f64)?;
                    let ent = snap.get("entitlement").and_then(Value::as_f64)?;
                    if ent > 0.0 {
                        Some((rem / ent) * 100.0)
                    } else {
                        None
                    }
                });

            if let Some(rem_pct) = percent_remaining {
                let rem_pct = rem_pct.clamp(0.0, 100.0);
                let used_pct = (100.0 - rem_pct).clamp(0.0, 100.0);
                if primary_percent.is_none() {
                    primary_percent = Some(rem_pct);
                    subcaption = label.into();
                }
                let count_detail = match (
                    snap.get("remaining").and_then(Value::as_i64),
                    snap.get("entitlement").and_then(Value::as_i64),
                ) {
                    (Some(r), Some(e)) => format!("剩余 {r}/{e} · {reset_text}"),
                    _ => reset_text.clone(),
                };
                metrics.push(QuotaMetric {
                    label: label.into(),
                    kind: MetricKind::Percentage {
                        remaining_percent: rem_pct,
                        used_percent: used_pct,
                        reset_label: count_detail,
                    },
                });
            }
        }
    }

    let headline = primary_percent
        .map(|p| format!("{}%", p.round() as i32))
        .unwrap_or_else(|| {
            if metrics
                .iter()
                .any(|m| matches!(m.kind, MetricKind::Unlimited { .. }))
            {
                "无限制".into()
            } else {
                "已订阅".into()
            }
        });

    if subcaption.is_empty() {
        subcaption = format!("{} 会员", tier.badge_text());
    }

    AgentQuotaReport {
        kind: AgentKind::Copilot,
        tier,
        status: AgentStatus::Ok,
        source_hint: source_hint.into(),
        captured_at: Some(unix_now()),
        headline,
        subcaption,
        primary_percent,
        metrics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_no_access_copilot() {
        let json = serde_json::json!({
            "copilot_plan": "individual",
            "access_type_sku": "no_access",
            "quota_reset_date": ""
        });
        let report = parse_copilot_user(&json, "GitHub CLI");
        assert_eq!(report.tier, MembershipTier::NoSubscription);
        assert_eq!(report.headline, "未订阅");
    }

    #[test]
    fn parses_pro_copilot_snapshots() {
        let json = serde_json::json!({
            "copilot_plan": "individual",
            "access_type_sku": "pro",
            "quota_reset_date": "2026-12-31T00:00:00Z",
            "quota_snapshots": {
                "premium_interactions": {
                    "unlimited": false,
                    "entitlement": 300,
                    "remaining": 240,
                    "percent_remaining": 80.0
                },
                "chat": { "unlimited": true },
                "completions": { "unlimited": true }
            }
        });

        let report = parse_copilot_user(&json, "GitHub CLI");
        assert_eq!(report.tier, MembershipTier::Pro);
        assert_eq!(report.headline, "80%");
        assert_eq!(report.metrics.len(), 3);
        assert_eq!(report.metrics[0].label, "高级请求");
    }
}
