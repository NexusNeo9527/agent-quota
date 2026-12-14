use crate::model::{AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, unix_now};
use std::{env, path::PathBuf};

fn local_report(kind: AgentKind, headline: &str) -> AgentQuotaReport {
    AgentQuotaReport {
        kind,
        tier: MembershipTier::Local,
        status: AgentStatus::Ok,
        captured_at: Some(unix_now()),
        headline: headline.into(),
        primary_percent: None,
        metrics: Vec::new(),
    }
}

pub fn probe_cursor() -> Option<AgentQuotaReport> {
    let appdata_dir = env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Cursor"))
        .filter(|p| p.exists());
    let exe_installed = env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Programs").join("cursor").join("Cursor.exe"))
        .is_some_and(|p| p.is_file());
    let home_cursor = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".cursor"))
        .filter(|p| {
            p.join("ide_state.json").is_file()
                || p.join("mcp.json").is_file()
                || p.join("extensions").is_dir()
                || p.join("projects").is_dir()
        });

    if appdata_dir.is_some() || exe_installed {
        Some(local_report(AgentKind::Cursor, "已安装"))
    } else if home_cursor.is_some() {
        Some(local_report(AgentKind::Cursor, "已配置"))
    } else {
        None
    }
}

pub fn probe_trae() -> Option<AgentQuotaReport> {
    let exists = env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Trae"))
        .is_some_and(|p| p.exists())
        || env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("Programs").join("Trae"))
            .is_some_and(|p| p.exists())
        || env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join(".trae"))
            .is_some_and(|p| p.exists());

    exists.then(|| local_report(AgentKind::Trae, "已安装"))
}

pub fn probe_windsurf() -> Option<AgentQuotaReport> {
    let exists = env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Windsurf"))
        .is_some_and(|p| p.exists())
        || env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join(".windsurf"))
            .is_some_and(|p| p.exists())
        || env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join(".codeium").join("windsurf"))
            .is_some_and(|p| p.exists());

    exists.then(|| local_report(AgentKind::Windsurf, "已安装"))
}

pub fn probe_kiro() -> Option<AgentQuotaReport> {
    let exists = env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Kiro"))
        .is_some_and(|p| p.exists())
        || env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join(".kiro"))
            .is_some_and(|p| p.exists());

    exists.then(|| local_report(AgentKind::Kiro, "已安装"))
}
