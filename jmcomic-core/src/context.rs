//! 运行时上下文。
//!
//! 这是把核心逻辑从 Tauri 中剥离出来的关键：桌面端原本通过 `AppHandle`
//! 作为“服务定位器”访问配置、`JmClient`、下载管理器、导出锁，并通过
//! `AppHandle` 发送事件。`AppContext` 用同名方法提供同样的能力，但不依赖
//! Tauri，因此命令行版、网页版、桌面版都能各自持有一个 `AppContext`。
//!
//! 事件不再直接发给前端，而是交给 [`EventEmitter`]：
//! - 命令行版用它把进度打印成纯文本；
//! - 桌面端用它转成 `tauri_specta::Event` 发给前端；
//! - 网页版以后可以用它推到 WebSocket/SSE。

use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use parking_lot::RwLock;
use tokio::runtime::Handle;

use crate::{
    config::Config, downloader::download_manager::DownloadManager, events::AppEvent,
    export::ComicExportLock, jm_client::JmClient,
};

/// 事件接收端。核心只负责产生事件，具体如何处理由外层（命令行/桌面/网页）决定。
pub trait EventEmitter: Send + Sync + 'static {
    fn emit(&self, event: AppEvent);
}

/// 丢弃所有事件的发射器（测试或不关心进度时用）。
pub struct NoopEmitter;

impl EventEmitter for NoopEmitter {
    fn emit(&self, _event: AppEvent) {}
}

/// 核心需要的目录。桌面端用 Tauri 的 `app_data_dir`/`temp_dir`，
/// 命令行版用 XDG 目录，由外层决定后传进来。
#[derive(Debug, Clone)]
pub struct Dirs {
    /// 配置文件、下载队列、日志所在目录（相当于桌面端的 `app_data_dir`）。
    pub data_dir: PathBuf,
    /// 临时目录（导出单文件 PDF/EPUB 时用）。
    pub temp_dir: PathBuf,
}

/// 不依赖 Tauri 的运行时上下文，持有核心的全部共享状态。
pub struct AppContext {
    config: Arc<RwLock<Config>>,
    jm_client: JmClient,
    export_lock: ComicExportLock,
    download_manager: OnceLock<DownloadManager>,
    events: Arc<dyn EventEmitter>,
    dirs: Dirs,
    rt: Handle,
}

impl AppContext {
    /// 构造上下文。必须在 Tokio 运行时内调用（`rt` 用于派生后台下载任务）。
    ///
    /// 注意 `AppContext` 与 `DownloadManager` 互相持有 `Arc`，构成引用环，
    /// 进程退出时不会被回收。对于全程存活的单例来说这是可接受的。
    pub fn new(
        config: Config,
        events: Arc<dyn EventEmitter>,
        dirs: Dirs,
        rt: Handle,
    ) -> Arc<Self> {
        let config = Arc::new(RwLock::new(config));
        let jm_client = JmClient::new(config.clone());
        let ctx = Arc::new(Self {
            config,
            jm_client,
            export_lock: ComicExportLock::new(),
            download_manager: OnceLock::new(),
            events,
            dirs,
            rt,
        });
        // 下载管理器需要回指上下文，因此先建好上下文再建它。
        let download_manager = DownloadManager::new(ctx.clone());
        let _ = ctx.download_manager.set(download_manager);
        ctx
    }

    pub fn get_config(&self) -> &RwLock<Config> {
        &self.config
    }

    /// 克隆配置的 `Arc`（`JmClient` 等需要独立持有）。
    pub fn config_arc(&self) -> Arc<RwLock<Config>> {
        self.config.clone()
    }

    pub fn get_jm_client(&self) -> &JmClient {
        &self.jm_client
    }

    pub fn get_download_manager(&self) -> &DownloadManager {
        self.download_manager
            .get()
            .expect("DownloadManager 必须在 AppContext::new 中初始化")
    }

    pub fn get_export_lock(&self) -> &ComicExportLock {
        &self.export_lock
    }

    /// 数据目录（配置、下载队列、日志）。
    pub fn app_data_dir(&self) -> PathBuf {
        self.dirs.data_dir.clone()
    }

    /// 临时目录。
    pub fn temp_dir(&self) -> PathBuf {
        self.dirs.temp_dir.clone()
    }

    /// 把当前配置写回磁盘。
    pub fn save_config(&self) -> eyre::Result<()> {
        self.config.read().save(&self.dirs.data_dir)
    }

    /// 发送一个事件。
    pub fn emit(&self, event: AppEvent) {
        self.events.emit(event);
    }

    /// 在核心运行时上派生一个后台任务。
    pub fn spawn<F>(&self, future: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.rt.spawn(future);
    }
}
