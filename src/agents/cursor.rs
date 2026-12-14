use crate::model::{
    AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric, unix_now,
};
use std::{env, path::PathBuf};

pub fn probe() -> Option<AgentQuotaReport> {
    let state_db = env::var_os("APPDATA").map(|p| {
        PathBuf::from(p)
            .join("Cursor")
            .join("User")
            .join("globalStorage")
            .join("state.vscdb")
    })?;

    if !state_db.is_file() {
        return None;
    }

    Some(AgentQuotaReport {
        kind: AgentKind::Cursor,
        tier: MembershipTier::Unknown,
        status: AgentStatus::Unavailable("未检测到可公开读取的 Cursor 额度接口".into()),
        source_hint: "本地安装".into(),
        captured_at: Some(unix_now()),
        headline: "已安装".into(),
        subcaption: "需在 Cursor 客户端内查看会员额度".into(),
        primary_percent: None,
        metrics: vec![QuotaMetric {
            label: "检测状态".into(),
            kind: MetricKind::Info {
                value: "已安装 Cursor".into(),
                detail: "本地 SQLite 状态未包含可直接查询的公开额度令牌".into(),
            },
        }],
    })
}
