use crate::model::{
    AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric, unix_now,
};
use serde_json::Value;
use std::{env, fs, path::PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub struct AntigravityMeta {
    pub version: Option<String>,
    pub signed_in: bool,
    pub is_gcp_tos: bool,
    pub onboarding_completed: bool,
}

pub fn probe() -> Option<AgentQuotaReport> {
    let home_dir = env::var_os("USERPROFILE").map(PathBuf::from);
    let agy_home = home_dir
        .as_ref()
        .map(|p| p.join(".gemini").join("antigravity"))
        .filter(|p| p.exists());
    let roaming_agy = env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Antigravity"))
        .filter(|p| p.exists());
    let local_prog = env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Programs").join("antigravity"))
        .filter(|p| p.join("Antigravity.exe").is_file() || p.exists());
    let local_agy = env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Antigravity"))
        .filter(|p| p.exists());

    if agy_home.is_none() && roaming_agy.is_none() && local_prog.is_none() && local_agy.is_none() {
        return None;
    }

    let version_raw = local_prog
        .as_ref()
        .and_then(|p| fs::read_to_string(p.join("version")).ok());
    let app_storage_raw = roaming_agy
        .as_ref()
        .and_then(|p| fs::read_to_string(p.join("app_storage.json")).ok());
    let state_pbtxt_raw = agy_home
        .as_ref()
        .and_then(|p| fs::read_to_string(p.join("antigravity_state.pbtxt")).ok());

    let meta = parse_antigravity_metadata(
        version_raw.as_deref(),
        app_storage_raw.as_deref(),
        state_pbtxt_raw.as_deref(),
    );

    Some(build_report(&meta))
}

pub fn parse_antigravity_metadata(
    version_raw: Option<&str>,
    app_storage_raw: Option<&str>,
    state_pbtxt_raw: Option<&str>,
) -> AntigravityMeta {
    let version = version_raw
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);

    let storage_json: Option<Value> = app_storage_raw.and_then(|s| serde_json::from_str(s).ok());
    let signed_in = storage_json
        .as_ref()
        .and_then(|v| v.get("jetski.onboarding.lastLoginUsername"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    let is_gcp_tos = storage_json
        .as_ref()
        .and_then(|v| v.get("jetski.onboarding.lastLoginIsGcpTos"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let onboarding_completed = state_pbtxt_raw
        .is_some_and(|text| text.contains("agent_onboarding_completed") && text.contains("COMPLETED"));

    AntigravityMeta {
        version,
        signed_in,
        is_gcp_tos,
        onboarding_completed,
    }
}

fn build_report(meta: &AntigravityMeta) -> AgentQuotaReport {
    let tier = if meta.is_gcp_tos {
        MembershipTier::Workspace
    } else if meta.signed_in {
        MembershipTier::Personal
    } else {
        MembershipTier::Local
    };

    let headline = if meta.signed_in {
        "已登录".to_owned()
    } else {
        "已安装".to_owned()
    };

    let mut metrics = Vec::new();
    if let Some(ver) = meta.version.as_deref() {
        metrics.push(QuotaMetric {
            label: "版本".into(),
            kind: MetricKind::Info {
                value: format!("v{ver}"),
                detail: String::new(),
            },
        });
    }

    let account_value = if meta.is_gcp_tos {
        "GCP Workspace"
    } else if meta.signed_in {
        "Google 个人"
    } else if meta.onboarding_completed {
        "未登录"
    } else {
        "未完成引导"
    };
    metrics.push(QuotaMetric {
        label: "账号".into(),
        kind: MetricKind::Info {
            value: account_value.into(),
            detail: String::new(),
        },
    });

    AgentQuotaReport {
        kind: AgentKind::Antigravity,
        tier,
        status: AgentStatus::Ok,
        captured_at: Some(unix_now()),
        headline,
        primary_percent: None,
        metrics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_personal_signed_in_antigravity() {
        let storage = r#"{"jetski.onboarding.lastLoginUsername":"user@example.com","jetski.onboarding.lastLoginIsGcpTos":false}"#;
        let state = "agent_onboarding_completed: AGENT_ONBOARDING_STATE_COMPLETED\n";
        let meta = parse_antigravity_metadata(Some("44.9.1\n"), Some(storage), Some(state));
        assert_eq!(meta.version.as_deref(), Some("44.9.1"));
        assert!(meta.signed_in);
        assert!(!meta.is_gcp_tos);
        assert!(meta.onboarding_completed);

        let report = build_report(&meta);
        assert_eq!(report.tier, MembershipTier::Personal);
        assert_eq!(report.headline, "已登录");
        assert!(!format!("{:?}", report.metrics).contains("user@example.com"));
    }

    #[test]
    fn parses_gcp_workspace_and_unsigned_states() {
        let gcp_storage = r#"{"jetski.onboarding.lastLoginUsername":"admin@corp.com","jetski.onboarding.lastLoginIsGcpTos":true}"#;
        let gcp_meta = parse_antigravity_metadata(None, Some(gcp_storage), None);
        let gcp_report = build_report(&gcp_meta);
        assert_eq!(gcp_report.tier, MembershipTier::Workspace);
        assert_eq!(gcp_report.headline, "已登录");

        let unsigned_meta = parse_antigravity_metadata(Some("44.9.1"), Some("{}"), None);
        let unsigned_report = build_report(&unsigned_meta);
        assert_eq!(unsigned_report.tier, MembershipTier::Local);
        assert_eq!(unsigned_report.headline, "已安装");
    }
}
