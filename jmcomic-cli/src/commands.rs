//! 各子命令的实现。业务逻辑都在 `jmcomic_core` 里，这里负责参数、输出与编排。

use std::collections::HashSet;
use std::io::Read;
use std::time::Duration;

use eyre::{bail, eyre, Context, Result};
use jmcomic_core::types::{Comic, SearchResultVariant};
use jmcomic_core::{export, ops, AppContext};

use crate::cli::{
    ConfigCommand, DownloadArgs, EpubDirectionArg, EpubLayoutArg, ExportArgs, ExportFormatArg,
    FavoritesCommand, GlobalOpts, InfoArgs, LoginArgs, SearchArgs,
};
use crate::progress::{self, DownloadOutcome};
use crate::runtime;

// ======== login ========

pub async fn login(global: &GlobalOpts, args: &LoginArgs) -> Result<()> {
    let (data_dir, mut config) = runtime::prepare(global)?;

    if args.password_stdin {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .wrap_err("从标准输入读取密码失败")?;
        config.password = buf.trim_end_matches(['\n', '\r']).to_string();
    }

    if config.username.trim().is_empty() {
        bail!("请用 --username 或环境变量 JMCOMIC_USERNAME 提供账号");
    }
    if config.password.is_empty() {
        bail!("请用 --password / JMCOMIC_PASSWORD，或 `login --password-stdin` 提供密码");
    }

    let ctx = runtime::context_noop(&config, &data_dir);
    let profile = ops::login(&ctx, &config.username, &config.password)
        .await
        .wrap_err("登录失败")?;

    config.save(&data_dir).wrap_err("保存配置失败")?;

    println!(
        "登录成功：{}（UID {}，等级 {}，金币 {}，收藏 {}/{}）",
        profile.username,
        profile.uid,
        profile.level_name,
        profile.coin,
        profile.album_favorites,
        profile.album_favorites_max
    );
    println!("账号已保存到 {}", data_dir.join("config.json").display());
    println!("提示：配置文件含明文密码，程序已将权限设为仅当前用户可读写（0600）。");
    Ok(())
}

// ======== search ========

pub async fn search(global: &GlobalOpts, args: &SearchArgs) -> Result<()> {
    let (data_dir, config) = runtime::prepare(global)?;
    let ctx = runtime::context_noop(&config, &data_dir);
    let _ = runtime::ensure_login(&ctx, &config, false).await;

    let result = ops::search(&ctx, &args.keyword, args.page, args.sort.into())
        .await
        .wrap_err("搜索失败")?;

    match result {
        SearchResultVariant::Comic(comic) => {
            if args.json {
                println!("{}", serde_json::to_string_pretty(&*comic)?);
            } else {
                println!("关键词精确命中了一部漫画：");
                print_comic_brief(&comic);
            }
        }
        SearchResultVariant::SearchResult(sr) => {
            if args.json {
                println!("{}", serde_json::to_string_pretty(&sr)?);
            } else {
                println!(
                    "关键词「{}」第 {} 页，共约 {} 条结果：",
                    args.keyword, args.page, sr.total
                );
                if sr.content.is_empty() {
                    println!("（本页没有结果）");
                }
                for comic in &sr.content {
                    let mark = if comic.is_downloaded { "  [已下载]" } else { "" };
                    println!("{:>9}  {}  —— {}{}", comic.id, comic.name, comic.author, mark);
                }
            }
        }
    }
    Ok(())
}

// ======== info ========

pub async fn info(global: &GlobalOpts, args: &InfoArgs) -> Result<()> {
    let (data_dir, config) = runtime::prepare(global)?;
    let ctx = runtime::context_noop(&config, &data_dir);
    let _ = runtime::ensure_login(&ctx, &config, false).await;

    let comic = ops::get_comic(&ctx, args.comic_id)
        .await
        .wrap_err("获取漫画信息失败")?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&comic)?);
        return Ok(());
    }

    print_comic_brief(&comic);
    if !comic.description.trim().is_empty() {
        println!("简介：{}", comic.description.trim());
    }
    println!("章节（共 {} 话）：", comic.chapter_infos.len());
    println!("  {:>4}  {:>10}  标题", "序号", "章节ID");
    for ch in &comic.chapter_infos {
        let mark = if ch.is_downloaded == Some(true) {
            "  [已下载]"
        } else {
            ""
        };
        println!(
            "  {:>4}  {:>10}  {}{}",
            ch.order, ch.chapter_id, ch.chapter_title, mark
        );
    }
    Ok(())
}

// ======== download ========

pub async fn download(global: &GlobalOpts, args: &DownloadArgs) -> Result<()> {
    let (data_dir, config) = runtime::prepare(global)?;
    let (ctx, receiver) = runtime::context_with_events(&config, &data_dir);
    let _ = runtime::ensure_login(&ctx, &config, false).await;

    let comic = ops::get_comic(&ctx, args.comic_id)
        .await
        .wrap_err("获取漫画信息失败")?;

    let wanted: Option<HashSet<i64>> = if args.chapters.is_empty() {
        None
    } else {
        let want: HashSet<i64> = args.chapters.iter().copied().collect();
        let known: HashSet<i64> = comic.chapter_infos.iter().map(|c| c.chapter_id).collect();
        for id in &args.chapters {
            if !known.contains(id) {
                eprintln!("警告：章节 {id} 不属于漫画 {}，已忽略", comic.id);
            }
        }
        Some(want)
    };

    let created = queue_comic_downloads(&ctx, &comic, wanted.as_ref(), args.force);
    if created.is_empty() {
        println!("没有需要下载的章节（都已下载完成，可用 --force 重新下载）。");
        return Ok(());
    }

    println!("漫画「{}」：开始下载 {} 个章节……", comic.name, created.len());
    let outcome = progress::wait_for_downloads(receiver, &created).await;
    report_outcome(&outcome)
}

// ======== favorites ========

pub async fn favorites(global: &GlobalOpts, command: &FavoritesCommand) -> Result<()> {
    match command {
        FavoritesCommand::List {
            folder,
            page,
            sort,
            json,
        } => {
            let (data_dir, config) = runtime::prepare(global)?;
            let ctx = runtime::context_noop(&config, &data_dir);
            runtime::ensure_login(&ctx, &config, true).await?;

            let result = ops::get_favorite_folder(&ctx, *folder, *page, (*sort).into())
                .await
                .wrap_err("获取收藏夹失败")?;

            if *json {
                println!("{}", serde_json::to_string_pretty(&result)?);
                return Ok(());
            }

            println!(
                "收藏夹（folder {folder}）第 {page} 页，共 {} 部：",
                result.total
            );
            for comic in &result.list {
                let mark = if comic.is_downloaded { "  [已下载]" } else { "" };
                println!("{:>9}  {}  —— {}{}", comic.id, comic.name, comic.author, mark);
            }
            if !result.folder_list.is_empty() {
                println!("可用收藏夹：");
                for folder in &result.folder_list {
                    println!("  {:>6}  {}", folder.fid, folder.name);
                }
            }
            Ok(())
        }
        FavoritesCommand::Download => favorites_download(global).await,
    }
}

async fn favorites_download(global: &GlobalOpts) -> Result<()> {
    let (data_dir, config) = runtime::prepare(global)?;
    let (ctx, receiver) = runtime::context_with_events(&config, &data_dir);
    runtime::ensure_login(&ctx, &config, true).await?;

    // 分页取回收藏夹全部漫画（folder 0 = 默认收藏夹）。
    let comic_ids = collect_favorite_comic_ids(&ctx).await?;
    if comic_ids.is_empty() {
        println!("收藏夹为空。");
        return Ok(());
    }
    println!("收藏夹共 {} 部漫画，开始逐部检查并下载未下载章节……", comic_ids.len());

    let interval = Duration::from_secs(config.download_all_favorites_interval_sec);
    let mut created = Vec::new();
    for (index, (comic_id, comic_name)) in comic_ids.iter().enumerate() {
        match ops::get_comic(&ctx, *comic_id).await {
            Ok(comic) => {
                let batch = queue_comic_downloads(&ctx, &comic, None, false);
                if !batch.is_empty() {
                    println!(
                        "[{}/{}] {}：新建 {} 个下载任务",
                        index + 1,
                        comic_ids.len(),
                        comic.name,
                        batch.len()
                    );
                }
                created.extend(batch);
            }
            Err(err) => {
                eprintln!(
                    "[{}/{}] 获取漫画「{comic_name}」({comic_id}) 失败，已跳过：{err:#}",
                    index + 1,
                    comic_ids.len()
                );
            }
        }
        if !interval.is_zero() {
            tokio::time::sleep(interval).await;
        }
    }

    if created.is_empty() {
        println!("收藏夹里所有漫画的章节都已下载完成，无需下载。");
        return Ok(());
    }

    println!("共创建 {} 个下载任务，等待下载完成……", created.len());
    let outcome = progress::wait_for_downloads(receiver, &created).await;
    report_outcome(&outcome)
}

/// 分页取回收藏夹（默认 folder）里的全部漫画 (comic_id, name)。
async fn collect_favorite_comic_ids(ctx: &AppContext) -> Result<Vec<(i64, String)>> {
    use jmcomic_core::types::FavoriteSort;

    let first = ops::get_favorite_folder(ctx, 0, 1, FavoriteSort::FavoriteTime)
        .await
        .wrap_err("获取收藏夹失败")?;
    let per_page = first.count.max(1);
    let page_count = (first.total / per_page) + 1;

    let mut seen = HashSet::new();
    let mut comics = Vec::new();
    for comic in first.list {
        if seen.insert(comic.id) {
            comics.push((comic.id, comic.name));
        }
    }
    for page in 2..=page_count {
        let result = ops::get_favorite_folder(ctx, 0, page, FavoriteSort::FavoriteTime)
            .await
            .wrap_err(format!("获取收藏夹第 {page} 页失败"))?;
        for comic in result.list {
            if seen.insert(comic.id) {
                comics.push((comic.id, comic.name));
            }
        }
    }
    Ok(comics)
}

// ======== export ========

pub async fn export(global: &GlobalOpts, args: &ExportArgs) -> Result<()> {
    let (data_dir, mut config) = runtime::prepare(global)?;
    // 合并与否由 CLI 的 --merge 显式决定，不再受配置里的 enable_merge_pdf 影响。
    config.enable_merge_pdf = false;
    let ctx = runtime::context_noop(&config, &data_dir);

    let comic = ops::get_downloaded_comics(&ctx)
        .into_iter()
        .find(|comic| comic.id == args.comic_id)
        .ok_or_else(|| {
            eyre!(
                "本地下载目录中找不到漫画 {}，请先用 `download {}` 下载",
                args.comic_id,
                args.comic_id
            )
        })?;

    let chapters = args.chapters.clone();
    match args.format {
        ExportFormatArg::Pdf => {
            if !chapters.is_empty() {
                export::pdf_chapters(&ctx, &comic, chapters).wrap_err("导出 PDF 失败")?;
            } else if args.merge {
                export::pdf_single(&ctx, &comic).wrap_err("导出单文件 PDF 失败")?;
            } else {
                export::pdf(&ctx, &comic).wrap_err("导出 PDF 失败")?;
            }
        }
        ExportFormatArg::Cbz => {
            if args.merge {
                eprintln!("提示：CBZ 为逐章节压缩包，--merge 对它无效，已忽略。");
            }
            if !chapters.is_empty() {
                export::cbz_chapters(&ctx, &comic, chapters).wrap_err("导出 CBZ 失败")?;
            } else {
                export::cbz(&ctx, &comic).wrap_err("导出 CBZ 失败")?;
            }
        }
        ExportFormatArg::Epub => {
            use jmcomic_core::export::{EpubLayout, EpubOptions, ReadingDirection};
            let direction = match args.epub_direction {
                Some(EpubDirectionArg::Ltr) => ReadingDirection::Ltr,
                Some(EpubDirectionArg::Rtl) | None => ReadingDirection::Rtl,
            };
            let layout = match args.epub_layout {
                Some(EpubLayoutArg::Reflow) => EpubLayout::Reflowable,
                Some(EpubLayoutArg::Auto) => EpubLayout::Auto,
                Some(EpubLayoutArg::Fixed) | None => EpubLayout::Fixed,
            };
            let options = EpubOptions {
                direction,
                layout,
                convert_webp_to_jpeg: args.epub_jpeg,
            };
            if !chapters.is_empty() {
                export::epub_chapters(&ctx, &comic, chapters, options)
                    .wrap_err("导出 EPUB 失败")?;
            } else if args.merge {
                export::epub_single(&ctx, &comic, options).wrap_err("导出单文件 EPUB 失败")?;
            } else {
                export::epub(&ctx, &comic, options).wrap_err("导出 EPUB 失败")?;
            }
        }
    }

    println!(
        "导出完成，文件在导出目录：{}",
        config.export_dir.display()
    );
    Ok(())
}

// ======== config ========

pub fn config(global: &GlobalOpts, command: &ConfigCommand) -> Result<()> {
    let (data_dir, config) = runtime::prepare(global)?;
    match command {
        ConfigCommand::Path => {
            println!("{}", data_dir.join("config.json").display());
        }
        ConfigCommand::Show => {
            let mut redacted = config;
            if !redacted.password.is_empty() {
                redacted.password = "***".to_string();
            }
            println!("{}", serde_json::to_string_pretty(&redacted)?);
        }
    }
    Ok(())
}

// ======== 共用小工具 ========

/// 为一部漫画创建下载任务，返回成功创建的 (chapter_id, 标题)。
fn queue_comic_downloads(
    ctx: &AppContext,
    comic: &Comic,
    wanted: Option<&HashSet<i64>>,
    force: bool,
) -> Vec<(i64, String)> {
    let download_manager = ctx.get_download_manager();
    let mut created = Vec::new();
    for chapter in &comic.chapter_infos {
        if let Some(wanted) = wanted {
            if !wanted.contains(&chapter.chapter_id) {
                continue;
            }
        }
        if !force && chapter.is_downloaded == Some(true) {
            continue;
        }
        match download_manager.create_download_task(comic.clone(), chapter.chapter_id) {
            Ok(()) => created.push((chapter.chapter_id, chapter.chapter_title.clone())),
            Err(err) => eprintln!(
                "警告：章节 {} 创建下载任务失败：{err:#}",
                chapter.chapter_id
            ),
        }
    }
    created
}

fn report_outcome(outcome: &DownloadOutcome) -> Result<()> {
    println!(
        "下载结束：成功 {}，失败 {}。",
        outcome.completed.len(),
        outcome.failed.len()
    );
    if outcome.failed.is_empty() {
        Ok(())
    } else {
        Err(eyre!(
            "有 {} 个章节下载失败：{:?}",
            outcome.failed.len(),
            outcome.failed
        ))
    }
}

fn print_comic_brief(comic: &Comic) {
    println!("漫画 ID：{}", comic.id);
    println!("标题：{}", comic.name);
    if !comic.author.is_empty() {
        println!("作者：{}", comic.author.join("、"));
    }
    if !comic.tags.is_empty() {
        println!("标签：{}", comic.tags.join("、"));
    }
    println!(
        "章节数：{}　浏览：{}　点赞：{}",
        comic.chapter_infos.len(),
        comic.total_views,
        comic.likes
    );
}
