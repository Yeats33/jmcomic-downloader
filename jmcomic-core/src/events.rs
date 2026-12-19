use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    context::AppContext,
    downloader::download_task_state::DownloadTaskState,
    types::{ChapterInfo, Comic},
};

/// 核心产生的所有事件的统一枚举。[`EventEmitter`](crate::context::EventEmitter)
/// 接收它，由外层决定如何处理（打印、转成 Tauri 事件、推到 WebSocket 等）。
#[derive(Debug, Clone)]
pub enum AppEvent {
    Download(DownloadEvent),
    DownloadAllFavorites(DownloadAllFavoritesEvent),
    UpdateDownloadedComics(UpdateDownloadedComicsEvent),
    ExportCbz(ExportCbzEvent),
    ExportPdf(ExportPdfEvent),
    ExportEpub(ExportEpubEvent),
    Log(LogEvent),
}

macro_rules! impl_emit {
    ($ty:ident, $variant:ident) => {
        impl $ty {
            /// 把事件交给上下文的 [`EventEmitter`](crate::context::EventEmitter)。
            ///
            /// 保留与桌面端原本 `事件.emit(&app)` 相同的调用形式，只是 `app`
            /// 现在是 [`AppContext`] 而不是 `AppHandle`。桌面端的 `tauri_specta::Event::emit`
            /// 仍可通过完全限定语法 `tauri_specta::Event::emit(ev, &handle)` 调用。
            pub fn emit(&self, app: &AppContext) {
                app.emit(AppEvent::$variant(self.clone()));
            }
        }
    };
}

impl_emit!(DownloadEvent, Download);
impl_emit!(DownloadAllFavoritesEvent, DownloadAllFavorites);
impl_emit!(UpdateDownloadedComicsEvent, UpdateDownloadedComics);
impl_emit!(ExportCbzEvent, ExportCbz);
impl_emit!(ExportPdfEvent, ExportPdf);
impl_emit!(ExportEpubEvent, ExportEpub);
impl_emit!(LogEvent, Log);

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    QueueOrder { chapter_ids: Vec<i64> },
    #[serde(rename_all = "camelCase")]
    Speed { speed: String },

    #[serde(rename_all = "camelCase")]
    Sleeping { chapter_id: i64, remaining_sec: u64 },

    #[serde(rename_all = "camelCase")]
    TaskCreate {
        state: DownloadTaskState,
        comic: Box<Comic>,
        chapter_info: Box<ChapterInfo>,
        downloaded_img_count: u32,
        total_img_count: u32,
    },

    #[serde(rename_all = "camelCase")]
    TaskDelete { chapter_id: i64 },

    #[serde(rename_all = "camelCase")]
    TaskUpdate {
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(tag = "event", content = "data")]
pub enum DownloadAllFavoritesEvent {
    #[serde(rename_all = "camelCase")]
    GetFavoritesStart,

    #[serde(rename_all = "camelCase")]
    GetComicsProgress { current: i64, total: i64 },

    #[serde(rename_all = "camelCase")]
    StartCreateDownloadTasks {
        comic_id: i64,
        comic_title: String,
        current: i64,
        total: i64,
    },

    #[serde(rename_all = "camelCase")]
    CreatingDownloadTask { comic_id: i64, current: i64 },

    #[serde(rename_all = "camelCase")]
    EndCreateDownloadTasks { comic_id: i64 },

    #[serde(rename_all = "camelCase")]
    GetComicsEnd,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(tag = "event", content = "data")]
pub enum UpdateDownloadedComicsEvent {
    #[serde(rename_all = "camelCase")]
    GetComicStart { total: i64 },

    #[serde(rename_all = "camelCase")]
    GetComicProgress { current: i64, total: i64 },

    #[serde(rename_all = "camelCase")]
    CreateDownloadTasksStart {
        comic_id: i64,
        comic_title: String,
        current: i64,
        total: i64,
    },

    #[serde(rename_all = "camelCase")]
    CreateDownloadTaskProgress { comic_id: i64, current: i64 },

    #[serde(rename_all = "camelCase")]
    CreateDownloadTasksEnd { comic_id: i64 },

    #[serde(rename_all = "camelCase")]
    GetComicEnd,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(tag = "event", content = "data")]
pub enum ExportCbzEvent {
    #[serde(rename_all = "camelCase")]
    Start {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    Progress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    Error { uuid: String },
    #[serde(rename_all = "camelCase")]
    End {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(tag = "event", content = "data")]
pub enum ExportPdfEvent {
    #[serde(rename_all = "camelCase")]
    CreateStart {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    CreateProgress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    CreateError { uuid: String },
    #[serde(rename_all = "camelCase")]
    CreateEnd {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },

    #[serde(rename_all = "camelCase")]
    MergeStart {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    MergeProgress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    MergeError { uuid: String },
    #[serde(rename_all = "camelCase")]
    MergeEnd {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(tag = "event", content = "data")]
pub enum ExportEpubEvent {
    #[serde(rename_all = "camelCase")]
    Start {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    Progress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    Error { uuid: String },
    #[serde(rename_all = "camelCase")]
    End {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[cfg_attr(feature = "tauri-bindings", derive(tauri_specta::Event))]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub json_raw: String,
}
