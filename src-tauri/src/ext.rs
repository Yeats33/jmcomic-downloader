//! 桌面端专用的 `AppHandle` 扩展。
//!
//! 核心逻辑现在通过 [`AppContext`] 访问配置、`JmClient`、下载管理器等，
//! 桌面端把 `Arc<AppContext>` 作为 Tauri 托管状态存起来。各 `#[tauri::command]`
//! 用 [`AppHandleExt::ctx`] 取回它，再调用 `jmcomic_core` 中的共享操作。

use std::sync::Arc;

use jmcomic_core::AppContext;
use tauri::{AppHandle, Manager};

pub trait AppHandleExt {
    /// 取回托管的运行时上下文。
    fn ctx(&self) -> Arc<AppContext>;
}

impl AppHandleExt for AppHandle {
    fn ctx(&self) -> Arc<AppContext> {
        self.state::<Arc<AppContext>>().inner().clone()
    }
}
