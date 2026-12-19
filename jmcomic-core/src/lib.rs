//! jmcomic 的下载/导出核心库，不依赖 Tauri/WebView/GTK。
//!
//! 由命令行版（`jmcomic-cli`）、桌面版（`src-tauri`）、以及以后的网页版共享。
//! 桌面端启用 `tauri-bindings` feature，为事件类型补上 `tauri_specta::Event`
//! 派生（用于生成前端 TypeScript 绑定）；默认不启用，保持零 Tauri 依赖。

pub mod cleanup;
pub mod config;
pub mod context;
pub mod downloader;
pub mod errors;
pub mod events;
pub mod export;
pub mod extensions;
pub mod integrity;
pub mod jm_client;
pub mod ops;
pub mod responses;
pub mod types;
pub mod utils;

pub use config::Config;
pub use context::{AppContext, Dirs, EventEmitter, NoopEmitter};
pub use errors::{install_custom_eyre_handler, CommandError, CommandResult};
pub use events::AppEvent;
