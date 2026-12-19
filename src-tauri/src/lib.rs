use std::path::Path;
use std::sync::Arc;

use eyre::WrapErr;
use jmcomic_core::events::{
    DownloadAllFavoritesEvent, DownloadEvent, ExportCbzEvent, ExportEpubEvent, ExportPdfEvent,
    LogEvent, UpdateDownloadedComicsEvent,
};
use jmcomic_core::{install_custom_eyre_handler, AppContext, AppEvent, Config, Dirs, EventEmitter};
use tauri::{Manager, Wry};

// TODO: 用prelude来消除警告
use crate::commands::*;
use crate::online_reader::{
    close_online_reader, open_online_chapter, start_online_reader, stream_online_page, OnlineReader,
};

mod commands;
mod ext;
mod logger;
mod online_reader;

/// 桌面端的事件接收端：把核心产生的 [`AppEvent`] 转成对应的 `tauri_specta`
/// 事件，经 `AppHandle` 发送给前端。核心本身不依赖 Tauri。
struct TauriEmitter {
    app: tauri::AppHandle,
}

impl EventEmitter for TauriEmitter {
    fn emit(&self, event: AppEvent) {
        // 这些事件类型在启用 `tauri-bindings` feature 时派生了 `tauri_specta::Event`。
        // 用完全限定语法调用 trait 方法，避免与核心里同名的 `emit(&AppContext)` 冲突。
        let _ = match event {
            AppEvent::Download(e) => tauri_specta::Event::emit(&e, &self.app),
            AppEvent::DownloadAllFavorites(e) => tauri_specta::Event::emit(&e, &self.app),
            AppEvent::UpdateDownloadedComics(e) => tauri_specta::Event::emit(&e, &self.app),
            AppEvent::ExportCbz(e) => tauri_specta::Event::emit(&e, &self.app),
            AppEvent::ExportPdf(e) => tauri_specta::Event::emit(&e, &self.app),
            AppEvent::ExportEpub(e) => tauri_specta::Event::emit(&e, &self.app),
            AppEvent::Log(e) => tauri_specta::Event::emit(&e, &self.app),
        };
    }
}

fn generate_context() -> tauri::Context<Wry> {
    tauri::generate_context!()
}

/// 构建`tauri-specta`的Builder, 用于收集命令/事件并生成TypeScript绑定
fn specta_builder() -> tauri_specta::Builder<Wry> {
    tauri_specta::Builder::<Wry>::new()
        .commands(tauri_specta::collect_commands![
            greet,
            get_config,
            save_config,
            login,
            search,
            get_comic,
            get_favorite_folder,
            get_weekly_info,
            get_weekly,
            get_user_profile,
            create_download_task,
            create_download_tasks,
            restore_download_queue,
            prioritize_download_task,
            get_chapter_downloaded_imgs,
            open_online_chapter,
            start_online_reader,
            stream_online_page,
            close_online_reader,
            pause_download_task,
            resume_download_task,
            cancel_download_task,
            delete_download_task,
            download_comic,
            download_all_favorites,
            update_downloaded_comics,
            delete_downloaded_comic,
            show_path_in_file_manager,
            sync_favorite_folder,
            get_downloaded_comics,
            inspect_chapter,
            repair_chapter_page,
            export_cbz,
            export_pdf,
            export_cbz_chapters,
            export_pdf_chapters,
            export_single_pdf,
            get_logs_dir_size,
            get_synced_comic,
            get_synced_comic_in_favorite,
            get_synced_comic_in_search,
            get_synced_comic_in_weekly,
            open_log_file,
        ])
        .events(tauri_specta::collect_events![
            DownloadEvent,
            DownloadAllFavoritesEvent,
            UpdateDownloadedComicsEvent,
            ExportCbzEvent,
            ExportPdfEvent,
            ExportEpubEvent,
            LogEvent,
        ])
}

// TODO: 添加Panic Doc
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    install_custom_eyre_handler().unwrap();

    let builder = specta_builder();

    #[cfg(debug_assertions)]
    export_bindings("../src/bindings.ts").expect("Failed to export typescript bindings");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);

            let app_data_dir = app
                .path()
                .app_data_dir()
                .wrap_err("failed to get app data dir")?;
            std::fs::create_dir_all(&app_data_dir).wrap_err(format!(
                "failed to create app data dir: {}",
                app_data_dir.display()
            ))?;
            let temp_dir = app.path().temp_dir().wrap_err("failed to get temp dir")?;

            let config = Config::load_or_create(&app_data_dir)?;

            // 把核心事件转成 tauri_specta 事件发给前端
            let emitter: Arc<dyn EventEmitter> = Arc::new(TauriEmitter {
                app: app.handle().clone(),
            });

            // 下载等后台任务使用的 Tokio 运行时：桌面端的 setup 不在 Tokio 上下文中，
            // 因此创建一个随进程存活的多线程运行时并把它的 Handle 交给 AppContext。
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .wrap_err("创建 Tokio 运行时失败")?;
            let rt_handle = rt.handle().clone();
            // 运行时随进程存活（worker 线程保持运行以执行后台下载任务）
            std::mem::forget(rt);

            let ctx = AppContext::new(
                config,
                emitter,
                Dirs {
                    data_dir: app_data_dir,
                    temp_dir,
                },
                rt_handle,
            );
            app.manage(ctx);
            app.manage(OnlineReader::default());

            logger::init(app.handle())?;

            Ok(())
        })
        .run(generate_context())
        .expect("error while running tauri application");
}

/// 把TypeScript绑定写入`path`
///
/// 不使用外部格式化工具(`prettier`): 它的存在与否取决于`PATH`，
/// 会导致同样的代码在不同环境下生成出不同的文件(产生大量无意义的diff)
fn export_bindings(path: impl AsRef<Path>) -> eyre::Result<()> {
    let path = path.as_ref();

    let content = specta_builder()
        .export_str(
            specta_typescript::Typescript::default()
                .bigint(specta_typescript::BigIntExportBehavior::Number)
                .header("// @ts-nocheck"), // 跳过检查
        )
        .map_err(eyre::Report::from)
        .wrap_err("生成TypeScript绑定失败")?;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).wrap_err(format!("创建目录`{}`失败", parent.display()))?;
    }
    std::fs::write(path, content).wrap_err(format!("写入文件`{}`失败", path.display()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    /// 重新生成`src/bindings.ts`(运行`cargo test`即可刷新TypeScript绑定)
    #[test]
    fn export_bindings() {
        super::export_bindings("../src/bindings.ts").expect("Failed to export typescript bindings");
    }
}
