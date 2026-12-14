use crate::model::{
    AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric, unix_now,
};
use std::{env, fs, path::PathBuf};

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

    let (tier, headline, metrics) = match default_model {
        Some(model) => (
            MembershipTier::ApiPayAsYouGo,
            "已配置".to_owned(),
            vec![QuotaMetric {
                label: "模型".into(),
                kind: MetricKind::Info {
                    value: model,
                    detail: String::new(),
                },
            }],
        ),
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
}
