use crate::{
    http::get_json,
    model::{
        AgentKind, AgentQuotaReport, AgentStatus, MembershipTier, MetricKind, QuotaMetric,
        format_currency_str, unix_now,
    },
};
use serde_json::Value;
use std::{env, fs, path::PathBuf};

fn opencode_paths() -> (Option<PathBuf>, Option<PathBuf>) {
    let auth_path = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".local").join("share").join("opencode").join("auth.json"))
        .filter(|p| p.is_file());

    let cfg_path = env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join(".config").join("opencode").join("opencode.json"))
        .filter(|p| p.is_file());

    (auth_path, cfg_path)
}

pub fn probe() -> Option<AgentQuotaReport> {
    let (auth_path, cfg_path) = opencode_paths();
    if auth_path.is_none() && cfg_path.is_none() {
        return None;
    }

    let auth_json: Option<Value> = auth_path
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok());
    let cfg_json: Option<Value> = cfg_path
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok());

    let mut providers: Vec<(String, String, String)> = Vec::new();
    if let Some(obj) = auth_json.as_ref().and_then(Value::as_object) {
        let mut keys: Vec<&String> = obj.keys().collect();
        keys.sort();
        for name in keys {
            let entry = &obj[name];
            let kind = entry
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("api")
                .to_owned();
            let key = entry
                .get("key")
                .or_else(|| entry.get("access"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            providers.push((name.clone(), kind, key));
        }
    }

    let mut metrics = Vec::new();
    let mut headline: Option<String> = None;
    let mut subcaption = String::new();
    let mut errors = Vec::new();

    for (provider, auth_type, key) in &providers {
        match provider.to_ascii_lowercase().as_str() {
            "deepseek" if !key.trim().is_empty() => match query_deepseek_balance(key) {
                Ok(metric) => {
                    if let MetricKind::Balance { ref formatted, .. } = metric.kind {
                        if headline.is_none() {
                            headline = Some(formatted.clone());
                            subcaption = "DeepSeek 余额".into();
                        }
                    }
                    metrics.push(metric);
                }
                Err(err) => {
                    errors.push(format!("DeepSeek: {err}"));
                    metrics.push(QuotaMetric {
                        label: "DeepSeek".into(),
                        kind: MetricKind::Info {
                            value: "查询失败".into(),
                            detail: err,
                        },
                    });
                }
            },
            "openrouter" if !key.trim().is_empty() => match query_openrouter_credits(key) {
                Ok(metric) => {
                    if let MetricKind::Balance { ref formatted, .. } = metric.kind {
                        if headline.is_none() {
                            headline = Some(formatted.clone());
                            subcaption = "OpenRouter 余额".into();
                        }
                    }
                    metrics.push(metric);
                }
                Err(err) => {
                    errors.push(format!("OpenRouter: {err}"));
                    metrics.push(QuotaMetric {
                        label: "OpenRouter".into(),
                        kind: MetricKind::Info {
                            value: "查询失败".into(),
                            detail: err,
                        },
                    });
                }
            },
            "siliconflow" if !key.trim().is_empty() => match query_siliconflow_balance(key) {
                Ok(metric) => {
                    if let MetricKind::Balance { ref formatted, .. } = metric.kind {
                        if headline.is_none() {
                            headline = Some(formatted.clone());
                            subcaption = "SiliconFlow 余额".into();
                        }
                    }
                    metrics.push(metric);
                }
                Err(err) => {
                    errors.push(format!("SiliconFlow: {err}"));
                    metrics.push(QuotaMetric {
                        label: "SiliconFlow".into(),
                        kind: MetricKind::Info {
                            value: "查询失败".into(),
                            detail: err,
                        },
                    });
                }
            },
            "moonshot" | "kimi" if !key.trim().is_empty() => match query_moonshot_balance(key) {
                Ok(metric) => {
                    if let MetricKind::Balance { ref formatted, .. } = metric.kind {
                        if headline.is_none() {
                            headline = Some(formatted.clone());
                            subcaption = "Moonshot 余额".into();
                        }
                    }
                    metrics.push(metric);
                }
                Err(err) => {
                    errors.push(format!("Moonshot: {err}"));
                    metrics.push(QuotaMetric {
                        label: provider_display_name(provider),
                        kind: MetricKind::Info {
                            value: "查询失败".into(),
                            detail: err,
                        },
                    });
                }
            },
            _ => {
                let mode_label = if auth_type.eq_ignore_ascii_case("oauth") {
                    "OAuth 已连接"
                } else {
                    "API 已配置"
                };
                metrics.push(QuotaMetric {
                    label: provider_display_name(provider),
                    kind: MetricKind::Info {
                        value: mode_label.into(),
                        detail: "无公开余额接口 · 按量计费".into(),
                    },
                });
            }
        }
    }

    if metrics.is_empty() {
        if let Some(model) = cfg_json
            .as_ref()
            .and_then(|c| c.get("model"))
            .and_then(Value::as_str)
        {
            metrics.push(QuotaMetric {
                label: "默认模型".into(),
                kind: MetricKind::Info {
                    value: model.to_owned(),
                    detail: "来自 opencode.json".into(),
                },
            });
        }
    }

    let final_headline = headline.unwrap_or_else(|| {
        if providers.is_empty() {
            "已安装".into()
        } else {
            format!("{} 个服务", providers.len())
        }
    });
    if subcaption.is_empty() {
        subcaption = if providers.is_empty() {
            "未配置服务商密钥".into()
        } else {
            format!("已配置 {} 个 API 服务商", providers.len())
        };
    }

    let status = if errors.is_empty() {
        AgentStatus::Ok
    } else {
        AgentStatus::Warning(errors.join("；"))
    };

    Some(AgentQuotaReport {
        kind: AgentKind::OpenCode,
        tier: MembershipTier::ApiPayAsYouGo,
        status,
        source_hint: "API 余额".into(),
        captured_at: Some(unix_now()),
        headline: final_headline,
        subcaption,
        primary_percent: None,
        metrics,
    })
}

fn provider_display_name(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "deepseek" => "DeepSeek".into(),
        "zhipuai" => "智谱 AI".into(),
        "modelscope" => "ModelScope".into(),
        "openrouter" => "OpenRouter".into(),
        "siliconflow" => "SiliconFlow".into(),
        "moonshot" | "kimi" => "Moonshot".into(),
        _ => raw.to_owned(),
    }
}

fn query_deepseek_balance(key: &str) -> Result<QuotaMetric, String> {
    let auth = format!("Bearer {key}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json"),
    ];
    let (status, json) = get_json("api.deepseek.com", "/user/balance", &headers)?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    parse_deepseek_balance(&json)
}

pub fn parse_deepseek_balance(json: &Value) -> Result<QuotaMetric, String> {
    let info = json
        .pointer("/balance_infos/0")
        .ok_or_else(|| "DeepSeek 未返回余额明细".to_string())?;
    let currency = info.get("currency").and_then(Value::as_str).unwrap_or("CNY");
    let total = info
        .get("total_balance")
        .and_then(Value::as_str)
        .unwrap_or("0.00");
    let topped = info
        .get("topped_up_balance")
        .and_then(Value::as_str)
        .unwrap_or("0.00");
    let granted = info
        .get("granted_balance")
        .and_then(Value::as_str)
        .unwrap_or("0.00");

    let formatted = format_currency_str(currency, total);
    let detail = format!(
        "充值 {} · 赠送 {}",
        format_currency_str(currency, topped),
        format_currency_str(currency, granted)
    );
    Ok(QuotaMetric {
        label: "DeepSeek 余额".into(),
        kind: MetricKind::Balance { formatted, detail },
    })
}

fn query_openrouter_credits(key: &str) -> Result<QuotaMetric, String> {
    let auth = format!("Bearer {key}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json"),
    ];
    let (status, json) = get_json("openrouter.ai", "/api/v1/credits", &headers)?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let total = json
        .pointer("/data/total_credits")
        .and_then(Value::as_f64)
        .ok_or_else(|| "未返回 credits".to_string())?;
    let usage = json
        .pointer("/data/total_usage")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let remaining = (total - usage).max(0.0);
    Ok(QuotaMetric {
        label: "OpenRouter 余额".into(),
        kind: MetricKind::Balance {
            formatted: format!("${remaining:.2}"),
            detail: format!("总额 ${total:.2} · 已用 ${usage:.2}"),
        },
    })
}

fn query_siliconflow_balance(key: &str) -> Result<QuotaMetric, String> {
    let auth = format!("Bearer {key}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json"),
    ];
    let (status, json) = get_json("api.siliconflow.cn", "/v1/user/info", &headers)?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let balance = json
        .pointer("/data/totalBalance")
        .and_then(|v| {
            v.as_str()
                .map(str::to_owned)
                .or_else(|| v.as_f64().map(|n| format!("{n:.2}")))
        })
        .ok_or_else(|| "未返回余额".to_string())?;
    Ok(QuotaMetric {
        label: "SiliconFlow 余额".into(),
        kind: MetricKind::Balance {
            formatted: format!("¥{balance}"),
            detail: "硅基流动账户可用余额".into(),
        },
    })
}

fn query_moonshot_balance(key: &str) -> Result<QuotaMetric, String> {
    let auth = format!("Bearer {key}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json"),
    ];
    let (status, json) = get_json("api.moonshot.cn", "/v1/users/me/balance", &headers)?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let available = json
        .pointer("/data/available_balance")
        .and_then(Value::as_f64)
        .ok_or_else(|| "未返回余额".to_string())?;
    Ok(QuotaMetric {
        label: "Moonshot 余额".into(),
        kind: MetricKind::Balance {
            formatted: format!("¥{available:.2}"),
            detail: "Kimi / Moonshot 可用余额".into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_deepseek_balance_json() {
        let json = serde_json::json!({
            "is_available": true,
            "balance_infos": [{
                "currency": "CNY",
                "total_balance": "0.67",
                "granted_balance": "0.00",
                "topped_up_balance": "0.67"
            }]
        });
        let metric = parse_deepseek_balance(&json).unwrap();
        assert_eq!(metric.label, "DeepSeek 余额");
        assert_eq!(
            metric.kind,
            MetricKind::Balance {
                formatted: "¥0.67".into(),
                detail: "充值 ¥0.67 · 赠送 ¥0.00".into()
            }
        );
    }
}
