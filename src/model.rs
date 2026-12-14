use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentKind {
    Codex,
    Claude,
    Antigravity,
    OpenCode,
    Kilo,
    Copilot,
    Omp,
    Cursor,
    Trae,
    Gemini,
    Windsurf,
    Kiro,
}

impl AgentKind {
    #[cfg(test)]
    pub const ALL: &'static [AgentKind] = &[
        Self::Codex,
        Self::Claude,
        Self::Antigravity,
        Self::OpenCode,
        Self::Kilo,
        Self::Copilot,
        Self::Omp,
        Self::Cursor,
        Self::Trae,
        Self::Gemini,
        Self::Windsurf,
        Self::Kiro,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Kilo => "kilo",
            Self::Copilot => "copilot",
            Self::Omp => "omp",
            Self::Cursor => "cursor",
            Self::Trae => "trae",
            Self::Gemini => "gemini",
            Self::Windsurf => "windsurf",
            Self::Kiro => "kiro",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::OpenCode => "OpenCode",
            Self::Kilo => "Kilo Code",
            Self::Copilot => "Copilot",
            Self::Omp => "OMP",
            Self::Cursor => "Cursor",
            Self::Trae => "Trae",
            Self::Gemini => "Gemini CLI",
            Self::Windsurf => "Windsurf",
            Self::Kiro => "Kiro",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembershipTier {
    Free,
    Go,
    Plus,
    Pro,
    ProPlus,
    Max5x,
    Max20x,
    Team,
    Business,
    Enterprise,
    Edu,
    Ultra,
    Workspace,
    Personal,
    Local,
    ApiPayAsYouGo,
    NoSubscription,
    Unknown,
}

impl MembershipTier {
    pub fn badge_text(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Go => "Go",
            Self::Plus => "Plus",
            Self::Pro => "Pro",
            Self::ProPlus => "Pro+",
            Self::Max5x => "Max 5x",
            Self::Max20x => "Max 20x",
            Self::Team => "Team",
            Self::Business => "Business",
            Self::Enterprise => "Enterprise",
            Self::Edu => "Edu",
            Self::Ultra => "Ultra",
            Self::Workspace => "Workspace",
            Self::Personal => "个人",
            Self::Local => "本地",
            Self::ApiPayAsYouGo => "API",
            Self::NoSubscription => "未订阅",
            Self::Unknown => "未知",
        }
    }

    pub fn from_plan_str(plan: &str) -> Self {
        match plan.trim().to_ascii_lowercase().as_str() {
            "free" | "free_limited_copilot" => Self::Free,
            "go" => Self::Go,
            "plus" => Self::Plus,
            "pro" | "individual" | "individual_pro" => Self::Pro,
            "pro_plus" | "pro+" | "individual_pro_plus" => Self::ProPlus,
            "max_5x" | "max5x" | "max" => Self::Max5x,
            "max_20x" | "max20x" => Self::Max20x,
            "team" => Self::Team,
            "business" => Self::Business,
            "enterprise" => Self::Enterprise,
            "edu" | "education" => Self::Edu,
            "ultra" => Self::Ultra,
            "workspace" => Self::Workspace,
            "api" | "api_key" => Self::ApiPayAsYouGo,
            "no_access" | "none" => Self::NoSubscription,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetricKind {
    Percentage {
        remaining_percent: f64,
        used_percent: f64,
        reset_label: String,
    },
    Balance {
        formatted: String,
        detail: String,
    },
    Unlimited {
        detail: String,
    },
    Info {
        value: String,
        detail: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuotaMetric {
    pub label: String,
    pub kind: MetricKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    Ok,
    Alert(String),
}

#[derive(Clone, Debug)]
pub struct AgentQuotaReport {
    pub kind: AgentKind,
    pub tier: MembershipTier,
    pub status: AgentStatus,
    pub captured_at: Option<i64>,
    pub headline: String,
    pub primary_percent: Option<f64>,
    pub metrics: Vec<QuotaMetric>,
}

impl AgentQuotaReport {
    pub fn has_live_quota(&self) -> bool {
        self.primary_percent.is_some()
            || self.metrics.iter().any(|m| {
                matches!(
                    m.kind,
                    MetricKind::Percentage { .. }
                        | MetricKind::Balance { .. }
                        | MetricKind::Unlimited { .. }
                )
            })
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn parse_timestamp(value: &str) -> Option<i64> {
    let trimmed = value.trim();
    if trimmed.len() < 19 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let number = |start: usize, len: usize| -> Option<i64> {
        trimmed.get(start..start + len)?.parse().ok()
    };
    let year = number(0, 4)?;
    let month = number(5, 2)?;
    let day = number(8, 2)?;
    let hour = number(11, 2)?;
    let minute = number(14, 2)?;
    let second = number(17, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut epoch =
        days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;

    if let Some(tail) = trimmed.get(19..) {
        if let Some(pos) = tail.find(['+', '-']) {
            let abs = 19 + pos;
            let sign = if bytes.get(abs) == Some(&b'+') { 1 } else { -1 };
            let tz_hour = trimmed
                .get(abs + 1..abs + 3)
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let tz_minute = trimmed
                .get(abs + 4..abs + 6)
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            epoch -= sign * (tz_hour * 3_600 + tz_minute * 60);
        }
    }
    Some(epoch)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * adjusted_month + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn window_label_minutes(minutes: i64) -> String {
    match minutes {
        300 => "5 小时额度".into(),
        10_080 => "7 天额度".into(),
        43_200 => "30 天额度".into(),
        value if value >= 1_440 && value % 1_440 == 0 => format!("{} 天额度", value / 1_440),
        value if value >= 60 && value % 60 == 0 => format!("{} 小时额度", value / 60),
        value if value > 0 => format!("{value} 分钟额度"),
        _ => "周期额度".into(),
    }
}

pub fn window_label_seconds(seconds: i64) -> String {
    if seconds <= 0 {
        return "周期额度".into();
    }
    window_label_minutes((seconds + 59) / 60)
}

pub fn countdown(resets_at: i64) -> String {
    if resets_at <= 0 {
        return "未知重置时间".into();
    }
    let remaining = (resets_at - unix_now()).max(0);
    if remaining == 0 {
        return "即将重置".into();
    }
    let days = remaining / 86_400;
    let hours = (remaining % 86_400) / 3_600;
    let minutes = (remaining % 3_600) / 60;
    if days > 0 {
        format!("{days}天 {hours}小时后重置")
    } else if hours > 0 {
        format!("{hours}小时 {minutes}分后重置")
    } else {
        format!("{}分钟后重置", minutes.max(1))
    }
}

pub fn freshness(captured_at: Option<i64>) -> String {
    let Some(ts) = captured_at else {
        return "刚刚".into();
    };
    let age = (unix_now() - ts).max(0);
    match age {
        0..=9 => "刚刚".into(),
        10..=59 => format!("{age}秒前"),
        60..=3_599 => format!("{}分钟前", age / 60),
        _ => format!("{}小时前", age / 3_600),
    }
}

pub fn currency_symbol(currency: &str) -> &'static str {
    match currency.trim().to_ascii_uppercase().as_str() {
        "CNY" | "RMB" => "¥",
        "USD" => "$",
        "EUR" => "€",
        _ => "",
    }
}

pub fn format_currency_str(currency: &str, amount: &str) -> String {
    let sym = currency_symbol(currency);
    let trimmed = amount.trim();
    if sym.is_empty() {
        format!("{trimmed} {currency}")
    } else {
        format!("{sym}{trimmed}")
    }
}

pub fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let clean = input.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for byte in clean.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }

    Some(out)
}

pub fn jwt_payload_json(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let decoded = decode_base64url(payload)?;
    serde_json::from_slice(&decoded).ok()
}

pub fn remaining_from_used(used_percent: f64) -> f64 {
    (100.0 - used_percent).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso_timestamps() {
        assert_eq!(parse_timestamp("2026-12-14T08:00:00Z"), Some(1_797_235_200));
        assert_eq!(
            parse_timestamp("2026-12-14T16:00:00+08:00"),
            Some(1_797_235_200)
        );
        assert_eq!(parse_timestamp("invalid"), None);
    }

    #[test]
    fn decodes_jwt_payload() {
        // {"https://api.openai.com/auth":{"chatgpt_plan_type":"free"}}
        let payload_b64 = "eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9wbGFuX3R5cGUiOiJmcmVlIn19";
        let jwt = format!("eyJhbGciOiJub25lIn0.{payload_b64}.sig");
        let parsed = jwt_payload_json(&jwt).expect("jwt payload should parse");
        assert_eq!(
            parsed
                .pointer("/https:~1~1api.openai.com~1auth/chatgpt_plan_type")
                .and_then(Value::as_str),
            Some("free")
        );
    }

    #[test]
    fn formats_window_labels() {
        assert_eq!(window_label_minutes(300), "5 小时额度");
        assert_eq!(window_label_minutes(10_080), "7 天额度");
        assert_eq!(window_label_minutes(43_200), "30 天额度");
        assert_eq!(window_label_seconds(18_000), "5 小时额度");
        assert_eq!(window_label_seconds(2_592_000), "30 天额度");
    }

    #[test]
    fn maps_membership_tiers() {
        assert_eq!(MembershipTier::from_plan_str("free"), MembershipTier::Free);
        assert_eq!(MembershipTier::from_plan_str("plus"), MembershipTier::Plus);
        assert_eq!(
            MembershipTier::from_plan_str("no_access"),
            MembershipTier::NoSubscription
        );
        assert_eq!(MembershipTier::Max20x.badge_text(), "Max 20x");
    }

    #[test]
    fn agent_ids_are_unique_and_live_quota_is_detected() {
        let mut ids: Vec<&str> = AgentKind::ALL.iter().map(|k| k.id()).collect();
        let total = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), total);

        let local_report = AgentQuotaReport {
            kind: AgentKind::Cursor,
            tier: MembershipTier::Local,
            status: AgentStatus::Ok,
            captured_at: None,
            headline: "已检测".into(),
            primary_percent: None,
            metrics: Vec::new(),
        };
        assert!(!local_report.has_live_quota());

        let balance_report = AgentQuotaReport {
            kind: AgentKind::OpenCode,
            tier: MembershipTier::ApiPayAsYouGo,
            status: AgentStatus::Ok,
            captured_at: None,
            headline: "¥0.67".into(),
            primary_percent: None,
            metrics: vec![QuotaMetric {
                label: "DeepSeek".into(),
                kind: MetricKind::Balance {
                    formatted: "¥0.67".into(),
                    detail: String::new(),
                },
            }],
        };
        assert!(balance_report.has_live_quota());
    }
}
