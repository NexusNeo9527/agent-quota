use crate::{agents::opencode, model::{AgentKind, AgentQuotaReport}};
use std::{env, path::PathBuf};

pub fn probe() -> Option<AgentQuotaReport> {
    let auth_path = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".local").join("share").join("kilo").join("auth.json"))
        .filter(|p| p.is_file());

    let cfg_dir = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".config").join("kilo"))
        .filter(|p| p.exists());

    let cfg_path = cfg_dir
        .as_ref()
        .map(|d| d.join("kilo.jsonc"))
        .filter(|p| p.is_file())
        .or_else(|| cfg_dir.filter(|d| d.is_dir()));

    opencode::probe_provider_auth(AgentKind::Kilo, auth_path, cfg_path, "kilo.jsonc")
}
