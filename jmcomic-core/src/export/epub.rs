//! EPUB 3 导出。
//!
//! 生成固定版式（pre-paginated，一页一图）或流式版式（reflowable，图片撑满宽度，
//! 适合长条漫）的漫画 EPUB，带封面、目录（nav.xhtml + 兼容旧阅读器的 toc.ncx）
//! 与尽量完整的元数据。既能每章一本，也能整部合成一本（带章节目录）。
//!
//! 与 PDF/CBZ 一样放在共享核心里：命令行版现在就用，桌面版/网页版以后也能直接复用。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use eyre::{eyre, OptionExt, WrapErr};
use image::ImageFormat;
use tracing::instrument;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::config::ExportSkipMode;
use crate::context::AppContext;
use crate::events::ExportEpubEvent;
use crate::export::{
    get_downloaded_chapters, get_downloaded_chapters_by_ids, get_image_paths, ComicExportLockGuard,
    ExportFormat,
};
use crate::types::{ChapterInfo, Comic};

/// 阅读方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingDirection {
    Ltr,
    Rtl,
}

impl ReadingDirection {
    fn as_str(self) -> &'static str {
        match self {
            ReadingDirection::Ltr => "ltr",
            ReadingDirection::Rtl => "rtl",
        }
    }
}

/// 版式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpubLayout {
    /// 固定版式，一页一图（适合普通漫画）。
    Fixed,
    /// 流式版式，图片撑满宽度（适合长条漫）。
    Reflowable,
    /// 按图片宽高比自动：特别高的竖图用流式，其余用固定版式。
    Auto,
}

/// EPUB 导出选项。
#[derive(Debug, Clone, Copy)]
pub struct EpubOptions {
    pub direction: ReadingDirection,
    pub layout: EpubLayout,
    /// 把 WebP/GIF 转成 JPEG，提升 Apple Books 等旧阅读器兼容性（默认保留原图）。
    pub convert_webp_to_jpeg: bool,
}

impl Default for EpubOptions {
    fn default() -> Self {
        // JM 多为日系漫画/本子，默认右到左（rtl）。
        Self {
            direction: ReadingDirection::Rtl,
            layout: EpubLayout::Fixed,
            convert_webp_to_jpeg: false,
        }
    }
}

/// 高宽比超过该值视为长条漫，Auto 模式下用流式版式。
const TALL_RATIO_THRESHOLD: f64 = 3.0;

// ======== 对外入口（与 pdf/cbz 对齐：导出锁 + 事件 + 跳过） ========

/// 每个已下载章节导出一本 EPUB。
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn epub(app: &AppContext, comic: &Comic, options: EpubOptions) -> eyre::Result<()> {
    let _guard = acquire_lock(app, comic)?;
    let skip_mode = app.get_config().read().export_skip_mode;
    let chapters = get_downloaded_chapters(&comic.chapter_infos);
    per_chapter(app, comic, chapters, skip_mode, options)
}

/// 指定章节各导出一本 EPUB（用户主动选择，不跳过）。
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn epub_chapters(
    app: &AppContext,
    comic: &Comic,
    chapter_ids: Vec<i64>,
    options: EpubOptions,
) -> eyre::Result<()> {
    let _guard = acquire_lock(app, comic)?;
    let chapters = get_downloaded_chapters_by_ids(&comic.chapter_infos, &chapter_ids);
    per_chapter(app, comic, chapters, ExportSkipMode::None, options)
}

/// 把整部漫画合成一本 EPUB（带章节目录）。
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
pub fn epub_single(app: &AppContext, comic: &Comic, options: EpubOptions) -> eyre::Result<()> {
    let _guard = acquire_lock(app, comic)?;
    let chapters = get_downloaded_chapters(&comic.chapter_infos);
    if chapters.is_empty() {
        return Err(eyre!("没有已下载的章节可导出"));
    }

    let event_uuid = uuid::Uuid::new_v4().to_string();
    ExportEpubEvent::Start {
        uuid: event_uuid.clone(),
        comic_title: comic.name.clone(),
        total: 1,
    }
    .emit(app);
    let mut error_guard = EpubErrorGuard {
        uuid: event_uuid.clone(),
        app,
        success: false,
    };

    let export_dir = comic.get_comic_export_dir(app).wrap_err("获取导出目录失败")?;
    let epub_dir = export_dir.join(ExportFormat::Epub.extension());
    std::fs::create_dir_all(&epub_dir)
        .wrap_err(format!("创建目录`{}`失败", epub_dir.display()))?;

    let comic_dir_name = comic
        .get_comic_download_dir_name()
        .wrap_err("获取漫画目录名失败")?;
    let out_path = epub_dir.join(format!("{comic_dir_name}.epub"));

    let built_chapters = collect_chapters(comic, &chapters)?;
    let meta = comic_meta(comic, None);
    write_epub(&out_path, &meta, &built_chapters, options)
        .wrap_err(format!("写入`{}`失败", out_path.display()))?;

    error_guard.success = true;
    ExportEpubEvent::Progress {
        uuid: event_uuid.clone(),
        current: 1,
    }
    .emit(app);
    ExportEpubEvent::End {
        uuid: event_uuid,
        comic_id: comic.id,
        chapter_export_dir: epub_dir,
    }
    .emit(app);
    Ok(())
}

// ======== 内部实现 ========

fn acquire_lock(app: &AppContext, comic: &Comic) -> eyre::Result<ComicExportLockGuard> {
    let export_lock = app.get_export_lock().clone();
    if !export_lock.try_acquire(comic.id) {
        return Err(eyre!("漫画`{}`正在导出，请稍后再试", comic.name));
    }
    Ok(ComicExportLockGuard {
        lock: export_lock,
        comic_id: comic.id,
    })
}

struct EpubErrorGuard<'a> {
    uuid: String,
    app: &'a AppContext,
    success: bool,
}

impl Drop for EpubErrorGuard<'_> {
    fn drop(&mut self) {
        if !self.success {
            ExportEpubEvent::Error {
                uuid: self.uuid.clone(),
            }
            .emit(self.app);
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn per_chapter(
    app: &AppContext,
    comic: &Comic,
    chapters: Vec<ChapterInfo>,
    skip_mode: ExportSkipMode,
    options: EpubOptions,
) -> eyre::Result<()> {
    let event_uuid = uuid::Uuid::new_v4().to_string();
    ExportEpubEvent::Start {
        uuid: event_uuid.clone(),
        comic_title: comic.name.clone(),
        total: chapters.len() as u32,
    }
    .emit(app);
    let mut error_guard = EpubErrorGuard {
        uuid: event_uuid.clone(),
        app,
        success: false,
    };

    let export_dir = comic.get_comic_export_dir(app).wrap_err("获取导出目录失败")?;
    let epub_root = export_dir.join(ExportFormat::Epub.extension());
    std::fs::create_dir_all(&epub_root)
        .wrap_err(format!("创建目录`{}`失败", epub_root.display()))?;

    let mut current = 0_u32;
    for chapter in &chapters {
        let chapter_dir_name = chapter
            .get_chapter_download_dir_name()
            .wrap_err("获取章节目录名失败")?;
        let relative = chapter
            .get_chapter_relative_dir(comic)
            .wrap_err("获取章节相对目录失败")?;
        let chapter_export_dir = match relative.parent() {
            Some(parent) => epub_root.join(parent),
            None => epub_root.clone(),
        };
        std::fs::create_dir_all(&chapter_export_dir)
            .wrap_err(format!("创建目录`{}`失败", chapter_export_dir.display()))?;
        let out_path = chapter_export_dir.join(format!("{chapter_dir_name}.epub"));

        if skip_mode == ExportSkipMode::SkipExisting && out_path.exists() {
            current += 1;
            ExportEpubEvent::Progress {
                uuid: event_uuid.clone(),
                current,
            }
            .emit(app);
            continue;
        }

        let built = collect_chapters(comic, std::slice::from_ref(chapter))?;
        let meta = comic_meta(comic, Some(chapter));
        write_epub(&out_path, &meta, &built, options)
            .wrap_err(format!("写入`{}`失败", out_path.display()))?;

        current += 1;
        ExportEpubEvent::Progress {
            uuid: event_uuid.clone(),
            current,
        }
        .emit(app);
    }

    error_guard.success = true;
    ExportEpubEvent::End {
        uuid: event_uuid,
        comic_id: comic.id,
        chapter_export_dir: epub_root,
    }
    .emit(app);
    Ok(())
}

/// 待写入的一章：标题 + 本章图片路径（按页序）。
struct BuiltChapter {
    title: String,
    images: Vec<PathBuf>,
}

fn collect_chapters(comic: &Comic, chapters: &[ChapterInfo]) -> eyre::Result<Vec<BuiltChapter>> {
    let mut built = Vec::new();
    for chapter in chapters {
        let dir = chapter
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;
        let images = get_image_paths(dir, false)
            .wrap_err(format!("获取`{}`中的图片失败", dir.display()))?;
        if images.is_empty() {
            continue;
        }
        built.push(BuiltChapter {
            title: chapter.chapter_title.clone(),
            images,
        });
    }
    let _ = comic;
    if built.is_empty() {
        return Err(eyre!("没有可导出的图片"));
    }
    Ok(built)
}

/// EPUB 元数据。API 里没有的字段一律留空（None / 空 Vec），不填占位或猜测值。
struct EpubMeta {
    identifier: String,
    title: String,
    language: String,
    creators: Vec<String>,
    subjects: Vec<String>,
    description: Option<String>,
    source: Option<String>,
    date: Option<String>,
    cover_path: Option<PathBuf>,
    /// 单章导出时的系列信息：(所属漫画名, 第几章)。
    series: Option<(String, i64)>,
}

fn comic_meta(comic: &Comic, chapter: Option<&ChapterInfo>) -> EpubMeta {
    let title = match chapter {
        Some(ch) if comic.chapter_infos.len() > 1 => export_title(&comic.name, &ch.chapter_title, true),
        // A one-chapter work is already a complete title. Chapter numbering
        // remains available in the navigation and chapter metadata.
        Some(_) | None => comic.name.clone(),
    };
    let series = chapter.map(|ch| (comic.name.clone(), ch.order));
    EpubMeta {
        identifier: format!("urn:jmcomic:{}", comic.id),
        title,
        // JM 漫画以中文（翻译）为主，dc:language 为 EPUB 必填项，默认 zh。
        language: "zh".to_string(),
        creators: comic.author.iter().filter(|a| !a.trim().is_empty()).cloned().collect(),
        subjects: comic.tags.iter().filter(|t| !t.trim().is_empty()).cloned().collect(),
        description: non_empty(&comic.description),
        source: Some(format!("https://18comic.vip/album/{}", comic.id)),
        // JM's addtime is a site ingestion/update timestamp, not a verified
        // publication date. Keep it out of dc:date to avoid misleading readers.
        date: None,
        cover_path: comic.get_cover_path().ok().filter(|p| p.exists()),
        series,
    }
}

fn export_title(work_title: &str, chapter_title: &str, include_chapter: bool) -> String {
    if include_chapter {
        format!("{work_title} - {chapter_title}")
    } else {
        work_title.to_string()
    }
}

// ======== EPUB 组装 ========

#[derive(Clone, Copy)]
enum PageLayout {
    Fixed { width: u32, height: u32 },
    Reflow,
}

struct PageItem {
    image_id: String,
    image_href: String,
    image_media_type: &'static str,
    page_id: String,
    page_href: String,
    layout: PageLayout,
}

#[allow(clippy::too_many_lines)]
fn write_epub(
    out_path: &Path,
    meta: &EpubMeta,
    chapters: &[BuiltChapter],
    options: EpubOptions,
) -> eyre::Result<()> {
    let file = std::fs::File::create(out_path)
        .wrap_err(format!("创建文件`{}`失败", out_path.display()))?;
    let mut zip = ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    // 1. mimetype 必须是第一个条目且不压缩
    zip.start_file("mimetype", stored)
        .wrap_err("写入 mimetype 失败")?;
    zip.write_all(b"application/epub+zip")?;

    // 2. container.xml
    zip.start_file("META-INF/container.xml", stored)?;
    zip.write_all(CONTAINER_XML.as_bytes())?;

    // 3. 样式
    zip.start_file("OEBPS/style.css", stored)?;
    zip.write_all(STYLE_CSS.as_bytes())?;

    // 4. 封面图片与封面页
    let cover_source = meta
        .cover_path
        .clone()
        .filter(|p| p.exists())
        .or_else(|| chapters.first().and_then(|c| c.images.first().cloned()))
        .ok_or_eyre("找不到可用作封面的图片")?;
    let cover_img = load_page_image(&cover_source, options.convert_webp_to_jpeg)
        .wrap_err("处理封面图片失败")?;
    zip.start_file(format!("OEBPS/image/cover.{}", cover_img.ext), stored)?;
    zip.write_all(&cover_img.bytes)?;
    zip.start_file("OEBPS/text/cover.xhtml", stored)?;
    zip.write_all(
        fixed_page_xhtml(
            "封面",
            &format!("../image/cover.{}", cover_img.ext),
            cover_img.width,
            cover_img.height,
        )
        .as_bytes(),
    )?;

    // 5. 逐章逐页写入图片与页面 XHTML
    let mut pages: Vec<PageItem> = Vec::new();
    let mut chapter_first_page: Vec<(String, String)> = Vec::new(); // (章节标题, 首页 href)
    let seq = AtomicU32::new(0);

    for chapter in chapters {
        let mut first_href: Option<String> = None;
        for image_path in &chapter.images {
            let n = seq.fetch_add(1, Ordering::Relaxed) + 1;
            let img = load_page_image(image_path, options.convert_webp_to_jpeg)
                .wrap_err(format!("处理图片`{}`失败", image_path.display()))?;
            let image_name = format!("{n:04}.{}", img.ext);
            let image_href = format!("image/{image_name}");
            zip.start_file(format!("OEBPS/{image_href}"), stored)?;
            zip.write_all(&img.bytes)?;

            let layout = decide_layout(options.layout, img.width, img.height);
            let page_name = format!("{n:04}.xhtml");
            let page_href = format!("text/{page_name}");
            let xhtml = match layout {
                PageLayout::Fixed { width, height } => fixed_page_xhtml(
                    &xml_escape(&chapter.title),
                    &format!("../image/{image_name}"),
                    width,
                    height,
                ),
                PageLayout::Reflow => {
                    reflow_page_xhtml(&xml_escape(&chapter.title), &format!("../image/{image_name}"))
                }
            };
            zip.start_file(format!("OEBPS/{page_href}"), stored)?;
            zip.write_all(xhtml.as_bytes())?;

            if first_href.is_none() {
                first_href = Some(page_href.clone());
            }
            pages.push(PageItem {
                image_id: format!("img-{n}"),
                image_href,
                image_media_type: img.media_type,
                page_id: format!("page-{n}"),
                page_href,
                layout,
            });
        }
        if let Some(href) = first_href {
            chapter_first_page.push((chapter.title.clone(), href));
        }
    }

    // 6. nav.xhtml（EPUB3 目录）
    zip.start_file("OEBPS/nav.xhtml", stored)?;
    zip.write_all(nav_xhtml(meta, &chapter_first_page).as_bytes())?;

    // 7. toc.ncx（兼容旧阅读器）
    zip.start_file("OEBPS/toc.ncx", stored)?;
    zip.write_all(toc_ncx(meta, &chapter_first_page).as_bytes())?;

    // 8. content.opf
    zip.start_file("OEBPS/content.opf", stored)?;
    zip.write_all(
        content_opf(meta, &pages, &cover_img, options.layout, options.direction).as_bytes(),
    )?;

    zip.finish().wrap_err("关闭 EPUB 失败")?;
    Ok(())
}

fn decide_layout(layout: EpubLayout, width: u32, height: u32) -> PageLayout {
    match layout {
        EpubLayout::Reflowable => PageLayout::Reflow,
        EpubLayout::Fixed => PageLayout::Fixed { width, height },
        EpubLayout::Auto => {
            #[allow(clippy::cast_precision_loss)]
            let ratio = if width == 0 {
                0.0
            } else {
                f64::from(height) / f64::from(width)
            };
            if ratio >= TALL_RATIO_THRESHOLD {
                PageLayout::Reflow
            } else {
                PageLayout::Fixed { width, height }
            }
        }
    }
}

struct LoadedImage {
    bytes: Vec<u8>,
    ext: &'static str,
    media_type: &'static str,
    width: u32,
    height: u32,
}

fn load_page_image(path: &Path, convert: bool) -> eyre::Result<LoadedImage> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    // 需要转 JPEG 的情况：WebP/GIF 等兼容性较差的格式
    if convert && matches!(ext.as_str(), "webp" | "gif") {
        let img = image::ImageReader::open(path)
            .wrap_err(format!("打开图片`{}`失败", path.display()))?
            .with_guessed_format()?
            .decode()
            .wrap_err("解码图片失败")?
            .to_rgb8();
        let (width, height) = img.dimensions();
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Jpeg)
            .wrap_err("编码 JPEG 失败")?;
        return Ok(LoadedImage {
            bytes,
            ext: "jpg",
            media_type: "image/jpeg",
            width,
            height,
        });
    }

    let (width, height) = image::image_dimensions(path)
        .wrap_err(format!("获取`{}`尺寸失败", path.display()))?;
    let bytes = std::fs::read(path).wrap_err(format!("读取`{}`失败", path.display()))?;
    let (ext, media_type) = match ext.as_str() {
        "png" => ("png", "image/png"),
        "webp" => ("webp", "image/webp"),
        "gif" => ("gif", "image/gif"),
        _ => ("jpg", "image/jpeg"),
    };
    Ok(LoadedImage {
        bytes,
        ext,
        media_type,
        width,
        height,
    })
}

// ======== XML / 模板 ========

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

const STYLE_CSS: &str = r"html, body { margin: 0; padding: 0; }
body.fixed { margin: 0; padding: 0; text-align: center; }
body.fixed img { display: block; margin: 0 auto; }
body.reflow { margin: 0; padding: 0; }
body.reflow img { max-width: 100%; height: auto; display: block; margin: 0 auto; }
";

fn fixed_page_xhtml(title: &str, image_src: &str, width: u32, height: u32) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head>
<meta charset="utf-8"/>
<title>{title}</title>
<meta name="viewport" content="width={width}, height={height}"/>
<link rel="stylesheet" type="text/css" href="../style.css"/>
</head>
<body class="fixed"><img src="{image_src}" alt="" width="{width}" height="{height}"/></body>
</html>
"#
    )
}

fn reflow_page_xhtml(title: &str, image_src: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head>
<meta charset="utf-8"/>
<title>{title}</title>
<link rel="stylesheet" type="text/css" href="../style.css"/>
</head>
<body class="reflow"><img src="{image_src}" alt=""/></body>
</html>
"#
    )
}

fn nav_xhtml(meta: &EpubMeta, chapters: &[(String, String)]) -> String {
    let lang = xml_escape(&meta.language);
    let mut items = String::new();
    items.push_str("      <li><a href=\"text/cover.xhtml\">封面</a></li>\n");
    for (title, href) in chapters {
        items.push_str(&format!(
            "      <li><a href=\"{}\">{}</a></li>\n",
            xml_escape(href),
            xml_escape(title)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{lang}" xml:lang="{lang}">
<head>
<meta charset="utf-8"/>
<title>目录</title>
</head>
<body>
<nav epub:type="toc" id="toc">
<h1>目录</h1>
<ol>
{items}</ol>
</nav>
</body>
</html>
"#
    )
}

fn toc_ncx(meta: &EpubMeta, chapters: &[(String, String)]) -> String {
    let mut nav_points = String::new();
    let mut order = 1;
    nav_points.push_str(&format!(
        "  <navPoint id=\"np-0\" playOrder=\"{order}\"><navLabel><text>封面</text></navLabel><content src=\"text/cover.xhtml\"/></navPoint>\n"
    ));
    for (i, (title, href)) in chapters.iter().enumerate() {
        order += 1;
        nav_points.push_str(&format!(
            "  <navPoint id=\"np-{}\" playOrder=\"{order}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/></navPoint>\n",
            i + 1,
            xml_escape(title),
            xml_escape(href)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
<head>
<meta name="dtb:uid" content="{uid}"/>
<meta name="dtb:depth" content="1"/>
<meta name="dtb:totalPageCount" content="0"/>
<meta name="dtb:maxPageNumber" content="0"/>
</head>
<docTitle><text>{title}</text></docTitle>
<navMap>
{nav_points}</navMap>
</ncx>
"#,
        uid = xml_escape(&meta.identifier),
        title = xml_escape(&meta.title),
    )
}

#[allow(clippy::too_many_lines)]
fn content_opf(
    meta: &EpubMeta,
    pages: &[PageItem],
    cover: &LoadedImage,
    layout: EpubLayout,
    direction: ReadingDirection,
) -> String {
    let base_layout = match layout {
        EpubLayout::Reflowable => "reflowable",
        EpubLayout::Fixed | EpubLayout::Auto => "pre-paginated",
    };

    // --- metadata ---
    let mut metadata = String::new();
    metadata.push_str(&format!(
        "    <dc:identifier id=\"pub-id\">{}</dc:identifier>\n",
        xml_escape(&meta.identifier)
    ));
    metadata.push_str(&format!(
        "    <dc:title>{}</dc:title>\n",
        xml_escape(&meta.title)
    ));
    metadata.push_str(&format!(
        "    <dc:language>{}</dc:language>\n",
        xml_escape(&meta.language)
    ));
    for (i, creator) in meta.creators.iter().enumerate() {
        metadata.push_str(&format!(
            "    <dc:creator id=\"creator-{i}\">{}</dc:creator>\n",
            xml_escape(creator)
        ));
    }
    for subject in &meta.subjects {
        metadata.push_str(&format!(
            "    <dc:subject>{}</dc:subject>\n",
            xml_escape(subject)
        ));
    }
    if let Some(description) = &meta.description {
        metadata.push_str(&format!(
            "    <dc:description>{}</dc:description>\n",
            xml_escape(description)
        ));
    }
    if let Some(source) = &meta.source {
        metadata.push_str(&format!("    <dc:source>{}</dc:source>\n", xml_escape(source)));
    }
    if let Some(date) = &meta.date {
        metadata.push_str(&format!("    <dc:date>{}</dc:date>\n", xml_escape(date)));
    }
    // EPUB3 必填：最后修改时间（W3CDTF，UTC）
    metadata.push_str(&format!(
        "    <meta property=\"dcterms:modified\">{}</meta>\n",
        now_w3cdtf()
    ));
    metadata.push_str(&format!(
        "    <meta property=\"rendition:layout\">{base_layout}</meta>\n"
    ));
    metadata.push_str("    <meta property=\"rendition:spread\">none</meta>\n");
    if let Some((collection, position)) = &meta.series {
        metadata.push_str(&format!(
            "    <meta property=\"belongs-to-collection\" id=\"series\">{}</meta>\n",
            xml_escape(collection)
        ));
        metadata
            .push_str("    <meta refines=\"#series\" property=\"collection-type\">series</meta>\n");
        metadata.push_str(&format!(
            "    <meta refines=\"#series\" property=\"group-position\">{position}</meta>\n"
        ));
        metadata.push_str(&format!(
            "    <meta name=\"calibre:series\" content=\"{}\"/>\n",
            xml_escape(collection)
        ));
        metadata.push_str(&format!(
            "    <meta name=\"calibre:series_index\" content=\"{position}\"/>\n"
        ));
    }
    // 旧阅读器识别封面
    metadata.push_str("    <meta name=\"cover\" content=\"cover-image\"/>\n");

    // --- manifest ---
    let mut manifest = String::new();
    manifest.push_str(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n",
    );
    manifest.push_str(
        "    <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n",
    );
    manifest.push_str("    <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n");
    manifest.push_str(&format!(
        "    <item id=\"cover-image\" href=\"image/cover.{}\" media-type=\"{}\" properties=\"cover-image\"/>\n",
        cover.ext, cover.media_type
    ));
    manifest.push_str(
        "    <item id=\"cover-page\" href=\"text/cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n",
    );
    for page in pages {
        manifest.push_str(&format!(
            "    <item id=\"{}\" href=\"{}\" media-type=\"{}\"/>\n",
            page.image_id, page.image_href, page.image_media_type
        ));
        manifest.push_str(&format!(
            "    <item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
            page.page_id, page.page_href
        ));
    }

    // --- spine ---
    let mut spine = String::new();
    // 封面页始终用固定版式
    let cover_props = if base_layout == "reflowable" {
        " properties=\"rendition:layout-pre-paginated\""
    } else {
        ""
    };
    spine.push_str(&format!(
        "    <itemref idref=\"cover-page\"{cover_props}/>\n"
    ));
    for page in pages {
        let props = match (base_layout, page.layout) {
            // Auto/Fixed 基准是 pre-paginated，流式页需要覆盖
            ("pre-paginated", PageLayout::Reflow) => {
                " properties=\"rendition:layout-reflowable\""
            }
            // reflowable 基准下，固定页需要覆盖
            ("reflowable", PageLayout::Fixed { .. }) => {
                " properties=\"rendition:layout-pre-paginated\""
            }
            _ => "",
        };
        spine.push_str(&format!(
            "    <itemref idref=\"{}\"{props}/>\n",
            page.page_id
        ));
    }

    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id" prefix="rendition: http://www.idpf.org/vocab/rendition/#">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
{metadata}  </metadata>
  <manifest>
{manifest}  </manifest>
  <spine toc="ncx" page-progression-direction="{dir}">
{spine}  </spine>
</package>
"#,
        dir = direction.as_str(),
    )
}

// ======== 工具 ========

fn non_empty(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn now_w3cdtf() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// 把“自 1970-01-01 起的天数”转成 (年, 月, 日)。Howard Hinnant 的 civil_from_days 算法。
#[allow(clippy::many_single_char_names)]
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    (y, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn write_png(path: &Path, w: u32, h: u32) {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            #[allow(clippy::cast_possible_truncation)]
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        img.save_with_format(path, image::ImageFormat::Png).unwrap();
    }

    fn sample_inputs(dir: &Path) -> (EpubMeta, Vec<BuiltChapter>) {
        let cover = dir.join("cover.png");
        write_png(&cover, 80, 120);
        let p1 = dir.join("0001.png");
        write_png(&p1, 80, 120);
        let p2 = dir.join("0002.png");
        write_png(&p2, 80, 400); // 细高长条，Auto 模式下走流式版式
        let p3 = dir.join("0003.png");
        write_png(&p3, 80, 120);

        let meta = EpubMeta {
            identifier: "urn:jmcomic:12345".to_string(),
            title: "测试漫画 - 第1话".to_string(),
            language: "zh".to_string(),
            creators: vec!["作者A".to_string(), "作者B".to_string()],
            subjects: vec!["标签1".to_string(), "标签2 & <符号>".to_string()],
            description: Some("简介 <含特殊字符 & 引号\">".to_string()),
            source: Some("https://18comic.vip/album/12345".to_string()),
            date: None,
            cover_path: Some(cover),
            series: Some(("测试漫画".to_string(), 1)),
        };
        let chapters = vec![
            BuiltChapter {
                title: "第1话".to_string(),
                images: vec![p1, p2],
            },
            BuiltChapter {
                title: "第2话".to_string(),
                images: vec![p3],
            },
        ];
        (meta, chapters)
    }

    #[test]
    fn builds_structurally_valid_epub() {
        let dir = std::env::temp_dir().join(format!("jmcomic-epub-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (meta, chapters) = sample_inputs(&dir);
        let out = dir.join("sample.epub");
        let options = EpubOptions {
            direction: ReadingDirection::Rtl,
            layout: EpubLayout::Auto,
            convert_webp_to_jpeg: false,
        };
        write_epub(&out, &meta, &chapters, options).unwrap();

        let file = std::fs::File::open(&out).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();

        // mimetype 必须是第一个条目且不压缩
        {
            let first = zip.by_index(0).unwrap();
            assert_eq!(first.name(), "mimetype");
            assert_eq!(first.compression(), zip::CompressionMethod::Stored);
        }
        {
            let mut mt = String::new();
            zip.by_name("mimetype")
                .unwrap()
                .read_to_string(&mut mt)
                .unwrap();
            assert_eq!(mt, "application/epub+zip");
        }

        let names: Vec<String> = zip.file_names().map(String::from).collect();
        for expected in [
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/toc.ncx",
            "OEBPS/style.css",
            "OEBPS/text/cover.xhtml",
        ] {
            assert!(names.iter().any(|n| n == expected), "缺少 {expected}");
        }

        let mut opf = String::new();
        zip.by_name("OEBPS/content.opf")
            .unwrap()
            .read_to_string(&mut opf)
            .unwrap();
        assert!(opf.contains("<dc:identifier id=\"pub-id\">urn:jmcomic:12345</dc:identifier>"));
        assert!(opf.contains("page-progression-direction=\"rtl\""));
        assert!(opf.contains("<meta property=\"dcterms:modified\">"));
        assert!(opf.contains("belongs-to-collection"));
        assert!(opf.contains("<dc:creator"));
        assert!(!opf.contains("<dc:date>"), "站点收录时间不可伪装成出版日期");
        // 转义正确：不能出现裸的 & 或 <含 在 description 文本里
        assert!(opf.contains("&amp;") && opf.contains("&lt;"));
        // Auto 模式下细高页被标为流式
        assert!(opf.contains("rendition:layout-reflowable"));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn single_chapter_title_keeps_work_name_and_merge_keeps_chapter_titles() {
        assert_eq!(export_title("作品原名", "第1话", false), "作品原名");
        assert_eq!(export_title("作品原名", "第1话", true), "作品原名 - 第1话");
        assert!(!export_title("作品原名", "Chapter 1", false).contains("Chapter 1"));
    }

    /// 生成一本样例 EPUB 到稳定路径，供外部 epubcheck 校验。默认忽略，
    /// 手动运行：`cargo test -p jmcomic-core --features ... -- --ignored epubcheck`
    #[test]
    #[ignore]
    fn write_sample_epub_for_epubcheck() {
        let dir = std::env::temp_dir().join("jmcomic-epubcheck-sample");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (meta, chapters) = sample_inputs(&dir);

        for (name, layout) in [
            ("fixed", EpubLayout::Fixed),
            ("auto", EpubLayout::Auto),
            ("reflow", EpubLayout::Reflowable),
        ] {
            let out = dir.join(format!("sample-{name}.epub"));
            let options = EpubOptions {
                direction: ReadingDirection::Rtl,
                layout,
                convert_webp_to_jpeg: false,
            };
            write_epub(&out, &meta, &chapters, options).unwrap();
            println!("wrote {}", out.display());
        }
    }
}
