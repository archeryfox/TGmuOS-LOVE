use serde::Deserialize;
use std::{env, fs, path::PathBuf};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TelegramConfig {
    #[serde(default)]
    pub api_id: i64,
    #[serde(default)]
    pub api_hash: String,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub proxy_type: Option<String>,
    #[serde(default)]
    pub proxy_server: Option<String>,
    #[serde(default)]
    pub proxy_port: Option<u32>,
    #[serde(default)]
    pub proxy_secret: Option<String>,
}

impl TelegramConfig {
    pub fn load() -> Result<Self, String> {
        let mut api_id = env::var("TG_API_ID").ok().and_then(|v| v.parse().ok());
        let mut api_hash = env::var("TG_API_HASH").ok();
        let mut environment = env::var("TG_ENVIRONMENT").ok();

        let mut config = if let Some(path) = env::var_os("TG_CONFIG") {
            read_config(&PathBuf::from(path))?
        } else {
            let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            let candidates = [
                PathBuf::from("/home/kyle/Projects/anbernics/TGmuOS-LOVE-rust/telegram.conf"),
                home.join(".config/Telegram/telegram.conf"),
                home.join(".config/tgmuos_love/telegram.conf"),
                home.join(".config/love_tg_native/telegram.conf"),
            ];
            candidates
                .into_iter()
                .find_map(|path| read_config(&path).ok())
                .unwrap_or_default()
        };

        if let Some(value) = api_id.take() {
            config.api_id = value;
        }
        if let Some(value) = api_hash.take() {
            config.api_hash = value;
        }
        if let Some(value) = environment.take() {
            config.environment = Some(value);
        }

        if config.api_id <= 0 {
            return Err("TG_API_ID or api_id is missing".to_owned());
        }
        if config.api_hash.trim().is_empty() {
            return Err("TG_API_HASH or api_hash is missing".to_owned());
        }
        Ok(config)
    }

    pub fn is_test_dc(&self) -> bool {
        self.environment.as_deref() == Some("test")
    }
}

fn read_config(path: &PathBuf) -> Result<TelegramConfig, String> {
    let text = fs::read_to_string(path).map_err(|_| "config is unavailable".to_owned())?;
    let mut config = TelegramConfig::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "api_id" => config.api_id = value.parse().unwrap_or_default(),
            "api_hash" => config.api_hash = value.to_owned(),
            "environment" => config.environment = Some(value.to_owned()),
            "proxy_type" => config.proxy_type = Some(value.to_owned()),
            "proxy_server" => config.proxy_server = Some(value.to_owned()),
            "proxy_port" => config.proxy_port = value.parse().ok(),
            "proxy_secret" => config.proxy_secret = Some(value.to_owned()),
            _ => {}
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::TelegramConfig;

    #[test]
    fn test_dc_is_explicit() {
        let mut config = TelegramConfig::default();
        assert!(!config.is_test_dc());
        config.environment = Some("test".to_owned());
        assert!(config.is_test_dc());
    }
}
