use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub disabled_agents: Vec<String>,
    pub only_live_quota: bool,
    pub refresh_interval_secs: u64,
    pub pinned: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            disabled_agents: Vec::new(),
            only_live_quota: false,
            refresh_interval_secs: 30,
            pinned: true,
        }
    }
}

impl AppSettings {
    pub fn settings_path() -> Option<PathBuf> {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("AgentQuota").join("settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::settings_path() else {
            return Self::default();
        };
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json_str(&content)
    }

    pub fn save(&self) {
        let Some(path) = Self::settings_path() else {
            return;
        };
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        if fs::create_dir_all(parent).is_ok() {
            let _ = fs::write(path, self.to_json_string());
        }
    }

    pub fn from_json_str(raw: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };

        let mut settings = Self::default();

        if let Some(arr) = value.get("disabled_agents").and_then(Value::as_array) {
            for item in arr {
                if let Some(id) = item.as_str() {
                    let clean = id.trim().to_ascii_lowercase();
                    if !clean.is_empty() && !settings.disabled_agents.contains(&clean) {
                        settings.disabled_agents.push(clean);
                    }
                }
            }
        }

        if let Some(only_live) = value.get("only_live_quota").and_then(Value::as_bool) {
            settings.only_live_quota = only_live;
        }

        if let Some(interval) = value.get("refresh_interval_secs").and_then(Value::as_u64) {
            settings.set_refresh_interval(interval);
        }

        if let Some(pinned) = value.get("pinned").and_then(Value::as_bool) {
            settings.pinned = pinned;
        }

        settings
    }

    pub fn to_json_string(&self) -> String {
        json!({
            "version": 1,
            "disabled_agents": self.disabled_agents,
            "only_live_quota": self.only_live_quota,
            "refresh_interval_secs": self.refresh_interval_secs,
            "pinned": self.pinned,
        })
        .to_string()
    }

    pub fn is_agent_enabled(&self, id: &str) -> bool {
        let target = id.trim().to_ascii_lowercase();
        !self.disabled_agents.iter().any(|item| item == &target)
    }

    pub fn set_agent_enabled(&mut self, id: &str, enabled: bool) {
        let target = id.trim().to_ascii_lowercase();
        if target.is_empty() {
            return;
        }
        if enabled {
            self.disabled_agents.retain(|item| item != &target);
        } else if !self.disabled_agents.contains(&target) {
            self.disabled_agents.push(target);
        }
    }

    pub fn toggle_agent(&mut self, id: &str) {
        let next = !self.is_agent_enabled(id);
        self.set_agent_enabled(id, next);
    }

    pub fn enable_all(&mut self) {
        self.disabled_agents.clear();
        self.only_live_quota = false;
    }

    pub fn set_refresh_interval(&mut self, secs: u64) {
        self.refresh_interval_secs = match secs {
            0 | 15 | 30 | 60 => secs,
            _ => 30,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_interval_normalization() {
        let mut s = AppSettings::default();
        assert!(s.is_agent_enabled("codex"));
        assert!(!s.only_live_quota);
        assert_eq!(s.refresh_interval_secs, 30);
        assert!(s.pinned);

        s.set_refresh_interval(15);
        assert_eq!(s.refresh_interval_secs, 15);
        s.set_refresh_interval(0);
        assert_eq!(s.refresh_interval_secs, 0);
        s.set_refresh_interval(999);
        assert_eq!(s.refresh_interval_secs, 30);
    }

    #[test]
    fn toggles_agents_and_roundtrips_json() {
        let mut s = AppSettings::default();
        s.toggle_agent("Cursor");
        s.toggle_agent("trae");
        s.only_live_quota = true;
        s.set_refresh_interval(60);
        s.pinned = false;

        assert!(!s.is_agent_enabled("cursor"));
        assert!(!s.is_agent_enabled("TRAE"));
        assert!(s.is_agent_enabled("codex"));

        let encoded = s.to_json_string();
        let decoded = AppSettings::from_json_str(&encoded);
        assert_eq!(decoded, s);

        let mut restored = decoded;
        restored.enable_all();
        assert!(restored.is_agent_enabled("cursor"));
        assert!(!restored.only_live_quota);
    }
}
