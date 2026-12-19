//! 高层业务操作（账号、搜索、信息、收藏、下载、本地库存）。
//!
//! 这些函数原本写在桌面端的 `#[tauri::command]` 里，现在抽到核心中，只依赖
//! [`AppContext`]，返回 `eyre::Result`。调用方自行决定如何呈现错误：
//! - 桌面端把它包成 `CommandError`（保留原来的错误标题）再返回给前端；
//! - 命令行版直接打印 `eyre` 的错误链并以非零退出码结束；
//! - 以后的网页版可以转成 HTTP 错误响应。
//!
//! 事件同样只经由 [`AppContext`] 的 [`EventEmitter`](crate::context::EventEmitter)
//! 发出，与具体前端无关。

use std::time::Duration;

use eyre::{eyre, WrapErr};
use indexmap::IndexMap;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tracing::{instrument, Instrument};
use walkdir::WalkDir;

use crate::{
    context::AppContext,
    events::{DownloadAllFavoritesEvent, UpdateDownloadedComicsEvent},
    extensions::{EyreReportToMessage, WalkDirEntryExt},
    responses::{GetUserProfileRespData, GetWeeklyInfoRespData},
    types::{
        ChapterInfo, Comic, FavoriteSort, GetFavoriteResult, GetWeeklyResult, SearchResultVariant,
        SearchSort,
    },
    utils,
};

// ======== 账号 ========

#[instrument(level = "error", skip_all)]
pub async fn login(
    app: &AppContext,
    username: &str,
    password: &str,
) -> eyre::Result<GetUserProfileRespData> {
    app.get_jm_client().login(username, password).await
}

#[instrument(level = "error", skip_all)]
pub async fn get_user_profile(app: &AppContext) -> eyre::Result<GetUserProfileRespData> {
    app.get_jm_client().get_user_profile().await
}

// ======== 搜索 / 漫画信息 ========

#[instrument(level = "error", skip_all, fields(keyword = keyword, page = page, sort = ?sort))]
pub async fn search(
    app: &AppContext,
    keyword: &str,
    page: i64,
    sort: SearchSort,
) -> eyre::Result<SearchResultVariant> {
    let search_resp = app.get_jm_client().search(keyword, page, sort).await?;
    SearchResultVariant::from_search_resp(app, search_resp)
}

#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn get_comic(app: &AppContext, aid: i64) -> eyre::Result<Comic> {
    utils::get_comic(app, aid).await
}

// ======== 收藏夹 / 每周必看 ========

#[instrument(level = "error", skip_all, fields(folder_id = folder_id, page = page, sort = ?sort))]
pub async fn get_favorite_folder(
    app: &AppContext,
    folder_id: i64,
    page: i64,
    sort: FavoriteSort,
) -> eyre::Result<GetFavoriteResult> {
    let resp = app
        .get_jm_client()
        .get_favorite_folder(folder_id, page, sort)
        .await?;
    GetFavoriteResult::from_resp_data(app, resp)
}

#[instrument(level = "error", skip_all)]
pub async fn get_weekly_info(app: &AppContext) -> eyre::Result<GetWeeklyInfoRespData> {
    app.get_jm_client().get_weekly_info().await
}

#[instrument(level = "error", skip_all, fields(category_id = category_id, type_id = type_id))]
pub async fn get_weekly(
    app: &AppContext,
    category_id: &str,
    type_id: &str,
) -> eyre::Result<GetWeeklyResult> {
    let resp = app.get_jm_client().get_weekly(category_id, type_id).await?;
    GetWeeklyResult::from_resp_data(app, resp)
}

/// 同步收藏夹（随便收藏再取消一个漫画以刷新服务端缓存）。
#[instrument(level = "error", skip_all)]
pub async fn sync_favorite_folder(app: &AppContext) -> eyre::Result<()> {
    let jm_client = app.get_jm_client();
    // 调用两次 toggle 是为了把新收藏的漫画再取消收藏
    let task1 = jm_client.toggle_favorite_comic(468_984);
    let task2 = jm_client.toggle_favorite_comic(468_984);
    let (resp1, resp2) = tokio::try_join!(task1, task2)?;
    if resp1.toggle_type == resp2.toggle_type {
        let toggle_type = resp1.toggle_type;
        return Err(eyre!("两个请求都是`{toggle_type:?}`操作"));
    }
    Ok(())
}

// ======== 下载 ========

/// 一键下载某部漫画中所有尚未下载的章节。
#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn download_comic(app: &AppContext, aid: i64) -> eyre::Result<()> {
    let download_manager = app.get_download_manager();

    let comic = utils::get_comic(app, aid)
        .await
        .wrap_err("获取漫画信息失败")?;

    let comic_title = &comic.name;

    let chapter_ids: Vec<i64> = comic
        .chapter_infos
        .iter()
        .filter(|chapter_info| chapter_info.is_downloaded != Some(true))
        .map(|chapter_info| chapter_info.chapter_id)
        .collect();

    if chapter_ids.is_empty() {
        return Err(eyre!(
            "漫画`{comic_title}`的所有章节都已存在于下载目录，无需重复下载"
        ));
    }

    for chapter_id in chapter_ids {
        download_manager.create_download_task(comic.clone(), chapter_id)?;
    }

    tracing::debug!("一键下载漫画成功，已为所有需要下载的章节创建下载任务");
    Ok(())
}

/// 下载整个收藏夹（遍历所有收藏页，为每部漫画未下载的章节创建下载任务）。
#[allow(clippy::cast_possible_wrap)]
#[instrument(level = "error", skip_all)]
pub async fn download_all_favorites(app: &AppContext) -> eyre::Result<()> {
    let config = app.get_config();
    let jm_client = app.get_jm_client().clone();
    let download_manager = app.get_download_manager();

    let mut favorite_comics = Vec::new();
    DownloadAllFavoritesEvent::GetFavoritesStart.emit(app);
    // 获取收藏夹第一页
    let first_page = jm_client
        .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
        .await
        .wrap_err("获取收藏夹失败")?;
    favorite_comics.extend(first_page.list);
    // 计算总页数
    let count = first_page.count;
    let total = first_page
        .total
        .parse::<i64>()
        .wrap_err("解析收藏夹总数失败")?;
    let page_count = (total / count) + 1;
    // 获取收藏夹剩余页
    let sem = std::sync::Arc::new(Semaphore::new(5));
    let mut join_set = JoinSet::new();
    for page in 2..=page_count {
        let jm_client = jm_client.clone();
        let sem = sem.clone();
        let get_favorite_task = async move {
            let _permit = sem.acquire().await?;
            let page = jm_client
                .get_favorite_folder(0, page, FavoriteSort::FavoriteTime)
                .await?;
            Ok::<_, eyre::Report>(page)
        };
        join_set.spawn(get_favorite_task.in_current_span());
    }
    while let Some(Ok(get_favorite_result)) = join_set.join_next().await {
        let page = get_favorite_result.wrap_err("获取收藏夹失败")?;
        favorite_comics.extend(page.list);
    }
    let total = favorite_comics.len() as i64;

    let interval_sec = config.read().download_all_favorites_interval_sec;
    for (i, favorite_comic) in favorite_comics.into_iter().enumerate() {
        let comic_title = &favorite_comic.name;
        let comic_id = match favorite_comic.id.parse::<i64>().wrap_err("将id解析为i64失败") {
            Ok(id) => id,
            Err(err) => {
                let err_title = format!("下载收藏夹过程中，获取漫画`{comic_title}`失败，已跳过");
                let message = err.to_message();
                tracing::error!(err_title, message);
                sleep(Duration::from_secs(interval_sec)).await;
                continue;
            }
        };

        let comic = match utils::get_comic(app, comic_id).await {
            Ok(comic) => comic,
            Err(err) => {
                let err_title = format!("下载收藏夹过程中，获取漫画`{comic_title}`失败，已跳过");
                let err = err.wrap_err("可能是频率太高，请手动去`配置`里调整`下载整个收藏夹时，每处理完一个收藏夹中的漫画后休息`");
                let message = err.to_message();
                tracing::error!(err_title, message);
                sleep(Duration::from_secs(interval_sec)).await;
                continue;
            }
        };

        let current = (i + 1) as i64;
        DownloadAllFavoritesEvent::GetComicsProgress { current, total }.emit(app);

        let chapter_infos: Vec<&ChapterInfo> = comic
            .chapter_infos
            .iter()
            .filter(|chapter_info| chapter_info.is_downloaded != Some(true))
            .collect();

        if chapter_infos.is_empty() {
            sleep(Duration::from_secs(interval_sec)).await;
            continue;
        }

        DownloadAllFavoritesEvent::StartCreateDownloadTasks {
            comic_id: comic.id,
            comic_title: comic.name.clone(),
            current: 0,
            total: chapter_infos.len() as i64,
        }
        .emit(app);

        for (current, chapter_info) in chapter_infos.into_iter().enumerate() {
            let current = current as i64 + 1;
            let _ = download_manager.create_download_task(comic.clone(), chapter_info.chapter_id);

            DownloadAllFavoritesEvent::CreatingDownloadTask {
                comic_id: comic.id,
                current,
            }
            .emit(app);

            sleep(Duration::from_millis(100)).await;
        }

        DownloadAllFavoritesEvent::EndCreateDownloadTasks { comic_id: comic.id }.emit(app);

        sleep(Duration::from_secs(interval_sec)).await;
    }
    DownloadAllFavoritesEvent::GetComicsEnd.emit(app);

    Ok(())
}

/// 更新库存：为每部已下载漫画检查并下载新增章节。
#[allow(clippy::cast_possible_wrap)]
#[instrument(level = "error", skip_all)]
pub async fn update_downloaded_comics(app: &AppContext) -> eyre::Result<()> {
    let config = app.get_config();
    let download_manager = app.get_download_manager();

    let downloaded_comics = get_downloaded_comics(app);

    let total = downloaded_comics.len() as i64;
    let interval_sec = config.read().update_downloaded_comics_interval_sec;
    UpdateDownloadedComicsEvent::GetComicStart { total }.emit(app);

    for (i, downloaded_comic) in downloaded_comics.into_iter().enumerate() {
        let comic_title = &downloaded_comic.name;
        let comic_id = downloaded_comic.id;
        let current = (i + 1) as i64;
        UpdateDownloadedComicsEvent::GetComicProgress { current, total }.emit(app);

        let comic = match utils::get_comic(app, comic_id)
            .await
            .wrap_err(format!("获取ID为`{comic_id}`的漫画失败"))
        {
            Ok(comic) => comic,
            Err(err) => {
                let err_title = format!("更新库存过程中，获取漫画`{comic_title}`失败，已跳过");
                let err = err.wrap_err("可能是频率太高，请手动去`配置`里调整`更新库存时，每处理完一个已下载的漫画后休息`");
                let message = err.to_message();
                tracing::error!(err_title, message);
                sleep(Duration::from_secs(interval_sec)).await;
                continue;
            }
        };

        let has_downloaded_chapter = comic
            .chapter_infos
            .iter()
            .any(|chapter_info| chapter_info.is_downloaded == Some(true));

        if !has_downloaded_chapter {
            sleep(Duration::from_secs(interval_sec)).await;
            continue;
        }

        let chapter_infos: Vec<&ChapterInfo> = comic
            .chapter_infos
            .iter()
            .filter(|chapter| chapter.is_downloaded != Some(true))
            .collect();

        if chapter_infos.is_empty() {
            sleep(Duration::from_secs(interval_sec)).await;
            continue;
        }

        UpdateDownloadedComicsEvent::CreateDownloadTasksStart {
            comic_id: comic.id,
            comic_title: comic.name.clone(),
            current: 0,
            total: chapter_infos.len() as i64,
        }
        .emit(app);

        for (i, chapter_info) in chapter_infos.into_iter().enumerate() {
            let chapter_id = chapter_info.chapter_id;
            let current = (i + 1) as i64;

            let _ = download_manager.create_download_task(comic.clone(), chapter_id);

            UpdateDownloadedComicsEvent::CreateDownloadTaskProgress {
                comic_id: comic.id,
                current,
            }
            .emit(app);

            sleep(Duration::from_millis(100)).await;
        }

        UpdateDownloadedComicsEvent::CreateDownloadTasksEnd { comic_id: comic.id }.emit(app);

        sleep(Duration::from_secs(interval_sec)).await;
    }

    UpdateDownloadedComicsEvent::GetComicEnd.emit(app);

    Ok(())
}

// ======== 本地库存 ========

/// 遍历下载目录，返回去重后的已下载漫画列表（按元数据文件修改时间倒序）。
#[allow(clippy::too_many_lines)]
#[instrument(level = "error", skip_all)]
pub fn get_downloaded_comics(app: &AppContext) -> Vec<Comic> {
    use std::path::PathBuf;

    let download_dir = app.get_config().read().download_dir.clone();
    // 遍历下载目录，获取所有漫画元数据文件的路径和修改时间
    let mut metadata_path_with_modify_time = Vec::new();
    for entry in WalkDir::new(&download_dir)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();

        if !entry.is_comic_metadata() {
            continue;
        }

        let metadata = match path
            .metadata()
            .map_err(eyre::Report::from)
            .wrap_err(format!("获取`{}`的metadata失败", path.display()))
        {
            Ok(metadata) => metadata,
            Err(err) => {
                let err_title = "获取已下载漫画的过程中遇到错误，已跳过";
                let message = err.to_message();
                tracing::error!(err_title, message);
                continue;
            }
        };

        let modify_time = match metadata
            .modified()
            .map_err(eyre::Report::from)
            .wrap_err(format!("获取`{}`的修改时间失败", path.display()))
        {
            Ok(modify_time) => modify_time,
            Err(err) => {
                let err_title = "获取已下载漫画的过程中遇到错误，已跳过";
                let message = err.to_message();
                tracing::error!(err_title, message);
                continue;
            }
        };

        metadata_path_with_modify_time.push((path.to_path_buf(), modify_time));
    }
    // 按照文件修改时间排序，最新的排在最前面
    metadata_path_with_modify_time.sort_by(|(_, a), (_, b)| b.cmp(a));

    let mut downloaded_comics = Vec::new();
    for (metadata_path, _) in metadata_path_with_modify_time {
        match Comic::from_metadata(&metadata_path) {
            Ok(comic) => downloaded_comics.push(comic),
            Err(err) => {
                let err_title = "获取已下载漫画的过程中遇到错误，已跳过";
                let message = err.to_message();
                tracing::error!(err_title, message);
            }
        }
    }
    // 按照漫画ID分组，以方便去重
    let mut comics_by_id: IndexMap<i64, Vec<Comic>> = IndexMap::new();
    for comic in downloaded_comics {
        comics_by_id.entry(comic.id).or_default().push(comic);
    }

    let mut unique_comics = Vec::new();
    for (_comic_id, mut comics) in comics_by_id {
        let comic_download_dirs: Vec<&PathBuf> = comics
            .iter()
            .filter_map(|comic| comic.comic_download_dir.as_ref())
            .collect();

        if comic_download_dirs.is_empty() {
            continue;
        }

        let chosen_download_dir = comic_download_dirs[0];

        if comics.len() > 1 {
            let dir_paths_string = comic_download_dirs
                .iter()
                .map(|path| format!("`{}`", path.display()))
                .collect::<Vec<String>>()
                .join(", ");
            let comic_title = &comics[0].name;
            let err_title = "获取已下载漫画的过程中遇到错误";
            let message = eyre!("所有版本路径: [{dir_paths_string}]")
                .wrap_err(format!(
                    "此次获取已下载漫画的结果中只保留版本`{}`",
                    chosen_download_dir.display()
                ))
                .wrap_err(format!(
                    "漫画`{comic_title}`在下载目录里有多个版本，请手动处理，只保留一个版本"
                ))
                .to_message();
            tracing::error!(err_title, message);
        }
        let chosen_comic = comics.remove(0);
        unique_comics.push(chosen_comic);
    }

    unique_comics
}
