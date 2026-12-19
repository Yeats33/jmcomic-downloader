use std::path::{Path, PathBuf};

use crate::types::{DownloadFormat, ProxyMode};
use serde::{Deserialize, Serialize};
use specta::Type;

const API_DOMAIN_1: &str = "www.cdnzack.cc";
const API_DOMAIN_2: &str = "www.cdnhth.cc";
const API_DOMAIN_3: &str = "www.cdnhth.net";
const API_DOMAIN_4: &str = "www.cdnbea.net";
const API_DOMAIN_5: &str = "www.cdn-mspjmapiproxy.xyz";

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub username: String,
    pub password: String,
    pub download_dir: PathBuf,
    pub export_dir: PathBuf,
    pub download_format: DownloadFormat,
    pub dir_fmt: String,
    pub proxy_mode: ProxyMode,
    pub proxy_host: String,
    pub proxy_port: u16,
    pub enable_file_logger: bool,
    pub chapter_concurrency: usize,
    pub chapter_download_interval_sec: u64,
    pub img_concurrency: usize,
    pub img_download_interval_sec: u64,
    pub download_all_favorites_interval_sec: u64,
    pub update_downloaded_comics_interval_sec: u64,
    pub api_domain_mode: ApiDomainMode,
    pub custom_api_domain: String,
    pub should_download_cover: bool,
    pub create_pdf_concurrency: usize,
    pub enable_merge_pdf: bool,
    /// 导出跳过模式
    pub export_skip_mode: ExportSkipMode,
    pub online_reader_prefetch_pages: usize,
}

impl Config {
    /// 从 `app_data_dir/config.json` 读取配置，不存在则创建默认配置并写回。
    ///
    /// 桌面端传 Tauri 的 `app_data_dir`，命令行版传 XDG 配置目录。
    pub fn load_or_create(app_data_dir: &Path) -> eyre::Result<Self> {
        std::fs::create_dir_all(app_data_dir)?;
        let config_path = app_data_dir.join("config.json");

        let config = if config_path.exists() {
            let config_string = std::fs::read_to_string(config_path)?;
            match serde_json::from_str(&config_string) {
                // 如果能够直接解析为Config，则直接返回
                Ok(config) => config,
                // 否则，将默认配置与文件中已有的配置合并
                // 以免新版本添加了新的配置项，用户升级到新版本后，所有配置项都被重置
                Err(_) => Config::merge_config(&config_string, app_data_dir),
            }
        } else {
            Config::default(app_data_dir)
        };
        config.save(app_data_dir)?;
        Ok(config)
    }

    pub fn save(&self, app_data_dir: &Path) -> eyre::Result<()> {
        std::fs::create_dir_all(app_data_dir)?;
        let config_path = app_data_dir.join("config.json");
        let config_string = serde_json::to_string_pretty(self)?;
        std::fs::write(&config_path, config_string)?;

        // The configuration contains the account password. Keep it private on
        // Unix even when the process umask is permissive, and also repair the
        // mode of an existing file after an upgrade.
        #[cfg(unix)]
        std::fs::set_permissions(
            &config_path,
            std::os::unix::fs::PermissionsExt::from_mode(0o600),
        )?;
        Ok(())
    }

    pub fn get_api_domain(&self) -> String {
        match self.api_domain_mode {
            ApiDomainMode::Domain1 => API_DOMAIN_1.to_string(),
            ApiDomainMode::Domain2 => API_DOMAIN_2.to_string(),
            ApiDomainMode::Domain3 => API_DOMAIN_3.to_string(),
            ApiDomainMode::Domain4 => API_DOMAIN_4.to_string(),
            ApiDomainMode::Domain5 => API_DOMAIN_5.to_string(),
            ApiDomainMode::Custom => self.custom_api_domain.clone(),
        }
    }

    pub fn get_api_domains(&self) -> Vec<String> {
        let selected = self.get_api_domain();
        if self.api_domain_mode == ApiDomainMode::Custom {
            return vec![selected];
        }

        let mut domains = [
            API_DOMAIN_1,
            API_DOMAIN_2,
            API_DOMAIN_3,
            API_DOMAIN_4,
            API_DOMAIN_5,
        ]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
        if let Some(index) = domains.iter().position(|domain| *domain == selected) {
            domains.rotate_left(index);
        }
        domains
    }

    fn merge_config(config_string: &str, app_data_dir: &Path) -> Config {
        let Ok(mut json_value) = serde_json::from_str::<serde_json::Value>(config_string) else {
            return Config::default(app_data_dir);
        };
        let serde_json::Value::Object(ref mut map) = json_value else {
            return Config::default(app_data_dir);
        };
        let Ok(default_config_value) = serde_json::to_value(Config::default(app_data_dir)) else {
            return Config::default(app_data_dir);
        };
        let serde_json::Value::Object(default_map) = default_config_value else {
            return Config::default(app_data_dir);
        };
        for (key, value) in default_map {
            map.entry(key).or_insert(value);
        }
        let Ok(config) = serde_json::from_value(json_value) else {
            return Config::default(app_data_dir);
        };
        config
    }

    fn default(app_data_dir: &Path) -> Config {
        let cpu_core_num = std::thread::available_parallelism()
            .map(std::num::NonZero::get)
            .unwrap_or(1);

        Config {
            username: String::new(),
            password: String::new(),
            download_dir: app_data_dir.join("漫画下载"),
            export_dir: app_data_dir.join("漫画导出"),
            download_format: DownloadFormat::default(),
            dir_fmt: "{comic_title}/{chapter_title}".to_string(),
            proxy_mode: ProxyMode::default(),
            proxy_host: "127.0.0.1".to_string(),
            proxy_port: 7890,
            enable_file_logger: true,
            chapter_concurrency: 3,
            chapter_download_interval_sec: 0,
            img_concurrency: 20,
            img_download_interval_sec: 0,
            download_all_favorites_interval_sec: 0,
            update_downloaded_comics_interval_sec: 0,
            api_domain_mode: ApiDomainMode::Domain2,
            custom_api_domain: API_DOMAIN_2.to_string(),
            should_download_cover: true,
            create_pdf_concurrency: cpu_core_num,
            enable_merge_pdf: true,
            export_skip_mode: ExportSkipMode::default(),
            online_reader_prefetch_pages: 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_routes_start_at_the_selected_route_and_wrap_once() {
        let config = Config::merge_config(r#"{"apiDomainMode":"Domain4"}"#, Path::new("/fixture"));

        let domains = config.get_api_domains();

        assert_eq!(
            domains,
            [
                API_DOMAIN_4,
                API_DOMAIN_5,
                API_DOMAIN_1,
                API_DOMAIN_2,
                API_DOMAIN_3
            ]
        );
    }

    #[test]
    fn custom_route_does_not_add_builtin_fallbacks() {
        let config = Config::merge_config(
            r#"{"apiDomainMode":"Custom","customApiDomain":"api.example.test:8443"}"#,
            Path::new("/fixture"),
        );

        let domains = config.get_api_domains();

        assert_eq!(domains, ["api.example.test:8443"]);
    }

    #[test]
    fn legacy_config_gains_reader_buffer_without_resetting_settings() {
        let config = Config::merge_config(
            r#"{"username":"reader","imgConcurrency":7}"#,
            Path::new("/fixture"),
        );

        assert_eq!(config.online_reader_prefetch_pages, 1);
        assert_eq!(config.username, "reader");
        assert_eq!(config.img_concurrency, 7);
    }

    #[test]
    fn reader_buffer_survives_config_serialization() {
        for pages in [0, 5, 50] {
            let mut config = Config::default(Path::new("/fixture"));
            config.online_reader_prefetch_pages = pages;

            let json = serde_json::to_string(&config).unwrap();
            let restored: Config = serde_json::from_str(&json).unwrap();

            assert_eq!(restored.online_reader_prefetch_pages, pages);
        }
    }

    #[cfg(unix)]
    #[test]
    fn config_file_is_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("jmcomic-config-test-{}", uuid::Uuid::new_v4()));
        let config = Config::default(&dir);
        config.save(&dir).unwrap();
        let mode = std::fs::metadata(dir.join("config.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ApiDomainMode {
    Domain1,
    #[default]
    Domain2,
    Domain3,
    Domain4,
    Domain5,
    Custom,
}

/// 导出跳过模式
#[derive(Default, Debug, Copy, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ExportSkipMode {
    /// 每次重新导出所有章节
    #[default]
    None,
    /// 跳过本地已存在的导出文件
    SkipExisting,
    /// 跳过曾导出过的章节（即使本地文件已删除）
    SkipExported,
}
