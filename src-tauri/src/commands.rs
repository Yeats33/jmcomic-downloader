//! Tauri 命令层：尽量做成 `jmcomic_core` 中共享操作的薄包装。
//!
//! 真正的业务逻辑都在 `jmcomic_core::{ops, export, integrity, utils}` 里，
//! 命令行版与以后的网页版也直接复用它们。这里只负责：
//! - 从 `AppHandle` 取回 [`AppContext`](jmcomic_core::AppContext)（见 [`crate::ext`]）；
//! - 把核心返回的 `eyre::Result` 包成前端需要的 `CommandError`（保留错误标题）；
//! - 处理少数真正依赖 Tauri 的能力（资源协议授权、打开文件管理器、文件日志等）。

use std::time::Duration;
use std::{
    fs::File,
    io::{BufRead, BufReader},
};

use eyre::{OptionExt, WrapErr};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;
use tracing::instrument;

use jmcomic_core::cleanup;
use jmcomic_core::downloader::download_manager::ChapterDownloadedImgs;
use jmcomic_core::errors::{CommandError, CommandResult};
use jmcomic_core::integrity::{self, ChapterHealth};
use jmcomic_core::responses::{GetUserProfileRespData, GetWeeklyInfoRespData};
use jmcomic_core::types::{
    Comic, ComicInFavorite, ComicInSearch, ComicInWeekly, FavoriteSort, GetFavoriteResult,
    GetWeeklyResult, LogMetadata, SearchResultVariant, SearchSort,
};
use jmcomic_core::{export, ops, utils, Config};

use crate::ext::AppHandleExt;
use crate::logger;

#[tauri::command]
#[specta::specta]
pub fn greet(name: &str) -> String {
    format!("Hello, {name}! You've been greeted from Rust!")
}

#[tauri::command]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all)]
pub fn get_config(app: AppHandle) -> Config {
    app.ctx().get_config().read().clone()
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all)]
pub fn save_config(app: AppHandle, config: Config) -> CommandResult<()> {
    let ctx = app.ctx();
    let config_state = ctx.get_config();
    let jm_client = ctx.get_jm_client();

    let proxy_changed = {
        let config_state = config_state.read();
        config_state.proxy_mode != config.proxy_mode
            || config_state.proxy_host != config.proxy_host
            || config_state.proxy_port != config.proxy_port
    };

    let enable_file_logger = config.enable_file_logger;
    let file_logger_changed = config_state.read().enable_file_logger != enable_file_logger;

    {
        let mut config_state = config_state.write();
        *config_state = config;
        ctx.save_config()
            .map_err(|err| CommandError::from("保存配置失败", err))?;
        tracing::debug!("保存配置成功");
    }

    if proxy_changed {
        jm_client.reload_client();
    }

    if file_logger_changed {
        if enable_file_logger {
            logger::reload_file_logger()
                .map_err(|err| CommandError::from("重新加载文件日志失败", err))?;
        } else {
            logger::disable_file_logger()
                .map_err(|err| CommandError::from("禁用文件日志失败", err))?;
        }
    }

    Ok(())
}

#[tauri::command]
#[specta::specta]
#[instrument(level = "error", skip_all)]
pub async fn login(
    app: AppHandle,
    username: String,
    password: String,
) -> CommandResult<GetUserProfileRespData> {
    ops::login(&app.ctx(), &username, &password)
        .await
        .map_err(|err| CommandError::from("登录失败", err))
}

#[tauri::command]
#[specta::specta]
#[instrument(level = "error", skip_all)]
pub async fn get_user_profile(app: AppHandle) -> CommandResult<GetUserProfileRespData> {
    ops::get_user_profile(&app.ctx())
        .await
        .map_err(|err| CommandError::from("获取用户信息失败", err))
}

#[tauri::command]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(keyword = keyword, page = page, sort = ?sort))]
pub async fn search(
    app: AppHandle,
    keyword: String,
    page: i64,
    sort: SearchSort,
) -> CommandResult<SearchResultVariant> {
    ops::search(&app.ctx(), &keyword, page, sort)
        .await
        .map_err(|err| CommandError::from("搜索失败", err))
}

#[tauri::command]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn get_comic(app: AppHandle, aid: i64) -> CommandResult<Comic> {
    ops::get_comic(&app.ctx(), aid)
        .await
        .map_err(|err| CommandError::from("获取漫画信息失败", err))
}

#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(folder_id = folder_id, page = page, sort = ?sort))]
pub async fn get_favorite_folder(
    app: AppHandle,
    folder_id: i64,
    page: i64,
    sort: FavoriteSort,
) -> CommandResult<GetFavoriteResult> {
    ops::get_favorite_folder(&app.ctx(), folder_id, page, sort)
        .await
        .map_err(|err| CommandError::from("获取收藏夹失败", err))
}

#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all)]
pub async fn get_weekly_info(app: AppHandle) -> CommandResult<GetWeeklyInfoRespData> {
    ops::get_weekly_info(&app.ctx())
        .await
        .map_err(|err| CommandError::from("获取每周必看信息失败", err))
}

#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(category_id = category_id, type_id = type_id))]
pub async fn get_weekly(
    app: AppHandle,
    category_id: String,
    type_id: String,
) -> CommandResult<GetWeeklyResult> {
    ops::get_weekly(&app.ctx(), &category_id, &type_id)
        .await
        .map_err(|err| CommandError::from("获取每周必看失败", err))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name, chapter_id = chapter_id))]
pub fn create_download_task(app: AppHandle, comic: Comic, chapter_id: i64) -> CommandResult<()> {
    app.ctx()
        .get_download_manager()
        .create_download_task(comic, chapter_id)
        .map_err(|err| CommandError::from("创建下载任务失败", err))?;
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
pub fn get_chapter_downloaded_imgs(
    app: AppHandle,
    comic: Comic,
    chapter_id: i64,
) -> CommandResult<ChapterDownloadedImgs> {
    let ctx = app.ctx();
    let downloaded_imgs = ctx
        .get_download_manager()
        .get_chapter_downloaded_imgs(&comic, chapter_id)
        .map_err(|err| {
            CommandError::from(&format!("获取章节ID为`{chapter_id}`的已下载图片失败"), err)
        })?;

    app.asset_protocol_scope()
        .allow_directory(&downloaded_imgs.download_dir, true)
        .map_err(|err| CommandError::from("授权阅读目录失败", err))?;

    Ok(downloaded_imgs)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn create_download_tasks(app: AppHandle, comic: Comic, chapter_ids: Vec<i64>) {
    app.ctx()
        .get_download_manager()
        .create_download_tasks(comic, &chapter_ids);
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
pub fn restore_download_queue(app: AppHandle) -> CommandResult<()> {
    app.ctx()
        .get_download_manager()
        .restore_download_queue()
        .map_err(|error| CommandError::from("恢复下载队列失败", error))
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
pub fn prioritize_download_task(app: AppHandle, chapter_id: i64) -> CommandResult<()> {
    app.ctx()
        .get_download_manager()
        .prioritize(chapter_id)
        .map_err(|error| CommandError::from("调整下载顺序失败", error))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
pub fn pause_download_task(app: AppHandle, chapter_id: i64) -> CommandResult<()> {
    app.ctx()
        .get_download_manager()
        .pause_download_task(chapter_id)
        .map_err(|err| CommandError::from("暂停下载任务失败", err))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
pub fn resume_download_task(app: AppHandle, chapter_id: i64) -> CommandResult<()> {
    app.ctx()
        .get_download_manager()
        .resume_download_task(chapter_id)
        .map_err(|err| CommandError::from("恢复下载任务失败", err))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
pub fn cancel_download_task(app: AppHandle, chapter_id: i64) -> CommandResult<()> {
    app.ctx()
        .get_download_manager()
        .cancel_download_task(chapter_id)
        .map_err(|err| {
            CommandError::from(&format!("取消章节ID为`{chapter_id}`的下载任务失败"), err)
        })?;
    tracing::debug!("取消章节ID为`{chapter_id}`的下载任务成功");
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
pub async fn delete_download_task(app: AppHandle, chapter_id: i64) -> CommandResult<()> {
    let ctx = app.ctx();
    let download_manager = ctx.get_download_manager();
    let _cleanup_guard = download_manager.cleanup_gate.clone().lock_owned().await;

    let removed_task = download_manager
        .delete_download_task(chapter_id)
        .map_err(|err| {
            CommandError::from(&format!("删除章节ID为`{chapter_id}`的下载任务失败"), err)
        })?;

    let _finished_writes =
        tokio::time::timeout(Duration::from_secs(5), removed_task.task.wait_until_stopped())
            .await
            .map_err(|err| CommandError::from("下载任务仍在写入，请稍后重试删除", err))?
            .map_err(|err| CommandError::from("等待下载任务结束失败", err))?;
    let download_dir = &removed_task.download_dir;

    let comic_download_dir = &removed_task.comic_download_dir;
    // 其他章节的任务还在下载时，保留漫画目录(它们需要写入临时目录)
    let other_tasks = download_manager.has_active_tasks_of_comic(comic_download_dir, chapter_id);

    removed_task
        .task
        .validate_cleanup_paths()
        .map_err(|err| CommandError::from("清理下载路径校验失败", err))?;
    cleanup::remove_dir_inside(&removed_task.temp_download_dir, download_dir)
        .await
        .map_err(|err| {
            CommandError::from(&format!("删除章节ID为`{chapter_id}`的下载任务失败"), err)
        })?;
    cleanup::remove_dir_inside(&removed_task.chapter_download_dir, download_dir)
        .await
        .map_err(|err| {
            CommandError::from(&format!("删除章节ID为`{chapter_id}`的下载任务失败"), err)
        })?;

    if other_tasks {
        tracing::debug!("漫画目录中存在其他下载任务，跳过删除漫画目录");
    } else if let Err(err) =
        cleanup::remove_comic_dir_if_no_chapters(comic_download_dir, download_dir).await
    {
        tracing::warn!(
            comic_download_dir = %comic_download_dir.display(),
            message = %err,
            "漫画目录为空但删除失败"
        );
    }

    download_manager.complete_delete_download_task(chapter_id);
    tracing::debug!("删除章节ID为`{chapter_id}`的下载任务成功");
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn download_comic(app: AppHandle, aid: i64) -> CommandResult<()> {
    ops::download_comic(&app.ctx(), aid)
        .await
        .map_err(|err| CommandError::from("一键下载漫画失败", err))
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all)]
pub async fn download_all_favorites(app: AppHandle) -> CommandResult<()> {
    ops::download_all_favorites(&app.ctx())
        .await
        .map_err(|err| CommandError::from("下载整个收藏夹失败", err))
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all)]
pub async fn update_downloaded_comics(app: AppHandle) -> CommandResult<()> {
    ops::update_downloaded_comics(&app.ctx())
        .await
        .map_err(|err| CommandError::from("更新库存失败", err))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub async fn delete_downloaded_comic(app: AppHandle, comic: Comic) -> CommandResult<()> {
    let ctx = app.ctx();
    let download_manager = ctx.get_download_manager();
    let _cleanup_guard = download_manager.cleanup_gate.clone().lock_owned().await;
    let comic_title = &comic.name;
    let comic_download_dir = comic
        .comic_download_dir
        .as_ref()
        .ok_or_eyre("`comic_download_dir`字段为`None`")
        .map_err(|err| CommandError::from(&format!("删除漫画`{comic_title}`失败"), err))?;

    if !comic_download_dir.exists() {
        return Ok(());
    }

    let download_dir = ctx.get_config().read().download_dir.clone();

    let resolved = cleanup::resolve_strictly_inside(comic_download_dir, &download_dir)
        .map_err(|err| CommandError::from(&format!("删除漫画`{comic_title}`失败"), err))?;
    let mut deleting = Vec::new();
    for chapter_id in download_manager.chapter_ids_of_comic(&resolved) {
        let task = download_manager
            .delete_download_task(chapter_id)
            .map_err(|err| CommandError::from("停止漫画下载任务失败", err))?;
        deleting.push((chapter_id, task));
    }
    let mut finished_writes = Vec::new();
    for (_, task) in &deleting {
        let writes = tokio::time::timeout(Duration::from_secs(5), task.task.wait_until_stopped())
            .await
            .map_err(|err| CommandError::from("漫画仍在写入，请稍后重试删除", err))?
            .map_err(|err| CommandError::from("等待漫画写入结束失败", err))?;
        finished_writes.push(writes);
    }
    for (_, task) in &deleting {
        task.task
            .validate_cleanup_paths()
            .map_err(|err| CommandError::from("清理漫画路径校验失败", err))?;
    }
    cleanup::remove_dir_inside(comic_download_dir, &download_dir)
        .await
        .map_err(|err| CommandError::from(&format!("删除漫画`{comic_title}`失败"), err))?;

    for (chapter_id, _) in &deleting {
        download_manager.complete_delete_download_task(*chapter_id);
    }

    tracing::debug!(comic_title, "删除已下载漫画成功");
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(path = path))]
pub fn show_path_in_file_manager(app: AppHandle, path: &str) -> CommandResult<()> {
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|err| CommandError::from("在文件管理器中打开失败", err))?;
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all)]
pub async fn sync_favorite_folder(app: AppHandle) -> CommandResult<()> {
    ops::sync_favorite_folder(&app.ctx())
        .await
        .map_err(|err| CommandError::from("同步收藏夹失败", err))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all)]
pub fn get_downloaded_comics(app: AppHandle) -> Vec<Comic> {
    ops::get_downloaded_comics(&app.ctx())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn inspect_chapter(
    app: AppHandle,
    comic_id: i64,
    chapter_id: i64,
    verify_remote: bool,
) -> CommandResult<ChapterHealth> {
    integrity::inspect(&app.ctx(), comic_id, chapter_id, verify_remote)
        .await
        .map_err(|error| CommandError::from("检查库存失败", error))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn repair_chapter_page(
    app: AppHandle,
    comic_id: i64,
    chapter_id: i64,
    page: u32,
) -> CommandResult<bool> {
    integrity::repair(&app.ctx(), comic_id, chapter_id, page)
        .await
        .map_err(|error| CommandError::from("修复页面失败", error))
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn export_cbz(app: AppHandle, comic: Comic) -> CommandResult<()> {
    export::cbz(&app.ctx(), &comic).map_err(|err| CommandError::from("导出cbz失败", err))?;
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn export_pdf(app: AppHandle, comic: Comic) -> CommandResult<()> {
    export::pdf(&app.ctx(), &comic).map_err(|err| CommandError::from("导出pdf失败", err))?;
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
pub fn export_cbz_chapters(
    app: AppHandle,
    comic: Comic,
    chapter_ids: Vec<i64>,
) -> CommandResult<()> {
    let comic_title = comic.name.clone();
    export::cbz_chapters(&app.ctx(), &comic, chapter_ids)
        .wrap_err(format!("漫画`{comic_title}`导出指定章节cbz失败"))
        .map_err(|err| CommandError::from("导出指定章节cbz失败", err))?;
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
pub fn export_pdf_chapters(
    app: AppHandle,
    comic: Comic,
    chapter_ids: Vec<i64>,
) -> CommandResult<()> {
    let comic_title = comic.name.clone();
    export::pdf_chapters(&app.ctx(), &comic, chapter_ids)
        .wrap_err(format!("漫画`{comic_title}`导出指定章节pdf失败"))
        .map_err(|err| CommandError::from("导出指定章节pdf失败", err))?;
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
#[allow(clippy::needless_pass_by_value)]
pub fn export_single_pdf(app: AppHandle, comic: Comic) -> CommandResult<()> {
    let comic_title = &comic.name;
    export::pdf_single(&app.ctx(), &comic)
        .wrap_err(format!("漫画`{comic_title}`导出单文件PDF失败"))
        .map_err(|err| CommandError::from("导出单文件PDF失败", err))?;
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all)]
pub fn get_logs_dir_size(app: AppHandle) -> CommandResult<u64> {
    let logs_dir = logger::logs_dir(&app)
        .wrap_err("获取日志目录失败")
        .map_err(|err| CommandError::from("获取日志目录大小失败", err))?;
    let logs_dir_size = std::fs::read_dir(&logs_dir)
        .wrap_err(format!("读取日志目录`{}`失败", logs_dir.display()))
        .map_err(|err| CommandError::from("获取日志目录大小失败", err))?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.metadata().ok())
        .map(|metadata| metadata.len())
        .sum::<u64>();
    tracing::debug!("获取日志目录大小成功");
    Ok(logs_dir_size)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn get_synced_comic(app: AppHandle, mut comic: Comic) -> CommandResult<Comic> {
    let id_to_dir_map = utils::create_id_to_dir_map(&app.ctx())
        .map_err(|err| CommandError::from("同步Comic字段失败", err))?;

    comic
        .update_fields(&id_to_dir_map)
        .map_err(|err| CommandError::from("同步Comic字段失败", err))?;

    Ok(comic)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn get_synced_comic_in_favorite(
    app: AppHandle,
    mut comic: ComicInFavorite,
) -> CommandResult<ComicInFavorite> {
    let id_to_dir_map = utils::create_id_to_dir_map(&app.ctx())
        .map_err(|err| CommandError::from("同步ComicInFavorite字段失败", err))?;

    comic.update_fields(&id_to_dir_map);

    Ok(comic)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn get_synced_comic_in_search(
    app: AppHandle,
    mut comic: ComicInSearch,
) -> CommandResult<ComicInSearch> {
    let id_to_dir_map = utils::create_id_to_dir_map(&app.ctx())
        .map_err(|err| CommandError::from("同步ComicInSearch字段失败", err))?;

    comic.update_fields(&id_to_dir_map);

    Ok(comic)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn get_synced_comic_in_weekly(
    app: AppHandle,
    mut comic: ComicInWeekly,
) -> CommandResult<ComicInWeekly> {
    let id_to_dir_map = utils::create_id_to_dir_map(&app.ctx())
        .map_err(|err| CommandError::from("同步ComicInWeekly字段失败", err))?;

    comic.update_fields(&id_to_dir_map);

    Ok(comic)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
#[instrument(level = "error", skip_all, fields(path = path))]
pub fn open_log_file(path: &str) -> CommandResult<Vec<LogMetadata>> {
    let log_file = File::open(path).map_err(|err| CommandError::from("打开日志文件失败", err))?;
    let reader = BufReader::new(log_file);

    let mut logs = Vec::new();
    let mut line_num = 0;

    for line_result in reader.lines() {
        line_num += 1;

        let line = line_result
            .wrap_err(format!("读取日志文件的第`{line_num}`行失败"))
            .map_err(|err| CommandError::from("打开日志文件失败", err))?;

        if line.trim().is_empty() {
            continue;
        }

        let log = serde_json::from_str::<LogMetadata>(&line)
            .wrap_err(format!("将日志文件的第`{line_num}`行解析为LogMetadata失败"))
            .map_err(|err| CommandError::from("打开日志文件失败", err))?;

        logs.push(log);
    }

    Ok(logs)
}
