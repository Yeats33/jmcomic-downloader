//! 运行时装配：目录解析、配置加载与覆盖、事件 sink、登录。
//!
//! 命令行版使用自己独立的 XDG 数据目录，不碰桌面版的配置和下载数据。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eyre::{eyre, Context, Result};
use jmcomic_core::types::ProxyMode;
use jmcomic_core::{AppContext, AppEvent, Config, Dirs, EventEmitter, NoopEmitter};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::cli::GlobalOpts;

/// 把核心事件转发到 channel，供命令行版消费（打印进度 / 判断下载完成）。
/// 这正是为网页版预留的那套事件接口：核心只产生 [`AppEvent`]，由订阅方决定如何处理。
struct ChannelEmitter {
    sender: UnboundedSender<AppEvent>,
}

impl EventEmitter for ChannelEmitter {
    fn emit(&self, event: AppEvent) {
        // 接收端已关闭时忽略错误（命令结束后不再关心事件）。
        let _ = self.sender.send(event);
    }
}

/// 解析配置/运行数据目录（含 config.json、下载队列、日志）。
pub fn resolve_data_dir(global: &GlobalOpts) -> Result<PathBuf> {
    if let Some(dir) = &global.data_dir {
        return Ok(dir.clone());
    }
    let base = dirs::config_dir()
        .ok_or_else(|| eyre!("无法确定 XDG 配置目录，请用 --data-dir 指定"))?;
    Ok(base.join("jmcomic-cli"))
}

/// 加载配置并套用命令行/环境变量的覆盖项（只改内存，不自动写回）。
pub fn load_config(data_dir: &Path, global: &GlobalOpts) -> Result<Config> {
    let mut config = Config::load_or_create(data_dir).wrap_err("加载配置失败")?;

    if let Some(output) = &global.output {
        config.download_dir = output.clone();
    }
    if let Some(export_dir) = &global.export_dir {
        config.export_dir = export_dir.clone();
    }
    if let Some(n) = global.chapter_concurrency {
        config.chapter_concurrency = n.max(1);
    }
    if let Some(n) = global.img_concurrency {
        config.img_concurrency = n.max(1);
    }
    if let Some(format) = global.image_format {
        config.download_format = format.into();
    }
    if let Some(mode) = global.proxy_mode {
        config.proxy_mode = mode.into();
    }
    if let Some(proxy) = &global.proxy {
        let (host, port) = parse_proxy(proxy)?;
        config.proxy_mode = ProxyMode::Custom;
        config.proxy_host = host;
        config.proxy_port = port;
    }
    if let Some(username) = &global.username {
        config.username = username.clone();
    }
    if let Some(password) = &global.password {
        config.password = password.clone();
    }

    Ok(config)
}

/// 解析形如 `http://127.0.0.1:7890` 或 `127.0.0.1:7890` 的代理为 (host, port)。
fn parse_proxy(proxy: &str) -> Result<(String, u16)> {
    let without_scheme = proxy
        .split_once("://")
        .map_or(proxy, |(_, rest)| rest)
        .trim_end_matches('/');
    let (host, port) = without_scheme
        .rsplit_once(':')
        .ok_or_else(|| eyre!("代理格式应为 host:port 或 http://host:port，收到 `{proxy}`"))?;
    let port: u16 = port
        .parse()
        .wrap_err(format!("代理端口无效：`{port}`"))?;
    if host.is_empty() {
        return Err(eyre!("代理主机为空：`{proxy}`"));
    }
    Ok((host.to_string(), port))
}

/// 解析数据目录并加载（含覆盖后的）配置。
pub fn prepare(global: &GlobalOpts) -> Result<(PathBuf, Config)> {
    let data_dir = resolve_data_dir(global)?;
    let config = load_config(&data_dir, global)?;
    Ok((data_dir, config))
}

/// 用丢弃事件的 [`NoopEmitter`] 构建上下文（搜索/信息/导出等不需要进度的命令）。
pub fn context_noop(config: &Config, data_dir: &Path) -> Arc<AppContext> {
    let dirs = Dirs {
        data_dir: data_dir.to_path_buf(),
        temp_dir: std::env::temp_dir(),
    };
    let emitter: Arc<dyn EventEmitter> = Arc::new(NoopEmitter);
    AppContext::new(
        config.clone(),
        emitter,
        dirs,
        tokio::runtime::Handle::current(),
    )
}

/// 构建带事件接收端的上下文（下载 / 整本收藏夹需要据此显示进度、判断完成）。
pub fn context_with_events(
    config: &Config,
    data_dir: &Path,
) -> (Arc<AppContext>, UnboundedReceiver<AppEvent>) {
    let dirs = Dirs {
        data_dir: data_dir.to_path_buf(),
        temp_dir: std::env::temp_dir(),
    };
    let (sender, receiver) = unbounded_channel();
    let emitter: Arc<dyn EventEmitter> = Arc::new(ChannelEmitter { sender });
    let ctx = AppContext::new(
        config.clone(),
        emitter,
        dirs,
        tokio::runtime::Handle::current(),
    );
    (ctx, receiver)
}

/// 需要登录的命令：有凭据则登录，没有则按 `required` 决定报错还是匿名继续。
///
/// 绝不打印密码。登录成功只打印用户名与等级等公开信息。
pub async fn ensure_login(ctx: &AppContext, config: &Config, required: bool) -> Result<bool> {
    let username = config.username.trim();
    let password = &config.password;
    if username.is_empty() || password.is_empty() {
        if required {
            return Err(eyre!(
                "此操作需要登录。请先运行 `jmcomic-cli login`，或设置 JMCOMIC_USERNAME / JMCOMIC_PASSWORD。"
            ));
        }
        return Ok(false);
    }

    match jmcomic_core::ops::login(ctx, username, password).await {
        Ok(profile) => {
            eprintln!("已登录：{}（等级 {}）", profile.username, profile.level_name);
            Ok(true)
        }
        Err(err) => {
            if required {
                Err(err.wrap_err("登录失败"))
            } else {
                eprintln!("提示：登录失败，将以未登录状态继续：{err:#}");
                Ok(false)
            }
        }
    }
}
