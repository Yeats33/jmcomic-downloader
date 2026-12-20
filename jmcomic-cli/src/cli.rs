//! 命令行参数定义（clap derive）。

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use jmcomic_core::types::{DownloadFormat, FavoriteSort, ProxyMode, SearchSort};

#[derive(Parser, Debug)]
#[command(
    name = "jmcomic-cli",
    version,
    about = "禁漫天堂下载器命令行版（无需图形界面，可在无头 Linux 服务器上运行）",
    long_about = "禁漫天堂下载器命令行版。\n\n\
        复用桌面版的下载/拼图还原/导出核心，不依赖 Tauri/WebView/GTK。\n\
        每次命令按需执行并在完成后退出，可由 cron/systemd timer 定时唤醒一次 CLI。\n\n\
        配置文件默认放在 XDG 配置目录下的 jmcomic-cli/config.json，\n\
        大部分设置也可用命令行参数或环境变量覆盖。",
    propagate_version = true
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalOpts,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args, Debug)]
pub struct GlobalOpts {
    /// 配置与运行数据目录（含 config.json、下载队列、日志）。默认为 XDG 配置目录下的 jmcomic-cli。
    #[arg(long, env = "JMCOMIC_DATA_DIR", global = true, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,

    /// 下载输出目录（覆盖配置文件里的 download_dir）。
    #[arg(long = "output", short = 'o', env = "JMCOMIC_OUTPUT", global = true, value_name = "DIR")]
    pub output: Option<PathBuf>,

    /// 导出输出目录（覆盖配置文件里的 export_dir）。
    #[arg(long, env = "JMCOMIC_EXPORT_DIR", global = true, value_name = "DIR")]
    pub export_dir: Option<PathBuf>,

    /// 章节并发数。
    #[arg(long, env = "JMCOMIC_CHAPTER_CONCURRENCY", global = true, value_name = "N")]
    pub chapter_concurrency: Option<usize>,

    /// 单章节内的图片并发数。
    #[arg(long, env = "JMCOMIC_IMG_CONCURRENCY", global = true, value_name = "N")]
    pub img_concurrency: Option<usize>,

    /// 图片保存格式（下载时使用）。导出格式请在 export 子命令中使用 --format。
    #[arg(long = "image-format", env = "JMCOMIC_FORMAT", global = true)]
    pub image_format: Option<FormatArg>,

    /// 代理模式。
    #[arg(long, value_enum, env = "JMCOMIC_PROXY_MODE", global = true)]
    pub proxy_mode: Option<ProxyModeArg>,

    /// 自定义代理，如 http://127.0.0.1:7890（等价于 --proxy-mode custom 并设置 host/port）。
    #[arg(long, env = "JMCOMIC_PROXY", global = true, value_name = "URL")]
    pub proxy: Option<String>,

    /// 账号（也可用环境变量 JMCOMIC_USERNAME；需要登录的命令会据此自动登录）。
    #[arg(long, env = "JMCOMIC_USERNAME", global = true, value_name = "NAME")]
    pub username: Option<String>,

    /// 密码（也可用环境变量 JMCOMIC_PASSWORD；更安全可用 `login --password-stdin`）。
    #[arg(long, env = "JMCOMIC_PASSWORD", global = true, value_name = "PASS", hide_env_values = true)]
    pub password: Option<String>,

    /// 日志级别：error/warn/info/debug/trace（默认 info，也可用 RUST_LOG 覆盖）。
    #[arg(long, global = true, value_name = "LEVEL")]
    pub log_level: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// 登录并把账号密码保存到配置文件，供后续命令自动登录。
    Login(LoginArgs),
    /// 搜索漫画（支持分页与排序）。
    Search(SearchArgs),
    /// 查看漫画信息与章节列表。
    Info(InfoArgs),
    /// 下载整部漫画：默认下载所有尚未下载的章节，也可用 --chapter 指定章节。
    Download(DownloadArgs),
    /// 收藏夹：列出或整本下载。
    Favorites(FavoritesArgs),
    /// 把已下载的漫画导出为 pdf/cbz/epub。
    Export(ExportArgs),
    /// 查看配置文件路径与当前配置。
    Config(ConfigArgs),
}

#[derive(Args, Debug)]
pub struct LoginArgs {
    /// 从标准输入读取一行作为密码（不在命令行或环境变量中暴露密码，适合脚本）。
    #[arg(long)]
    pub password_stdin: bool,
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    /// 搜索关键词。
    pub keyword: String,
    /// 页码（从 1 开始）。
    #[arg(long, default_value_t = 1)]
    pub page: i64,
    /// 排序方式。
    #[arg(long, value_enum, default_value_t = SortArg::Latest)]
    pub sort: SortArg,
    /// 以 JSON 输出结果。
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct InfoArgs {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 以 JSON 输出结果。
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct DownloadArgs {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 要下载的章节 ID（可重复指定）。不指定则下载该漫画的全部章节。
    #[arg(long = "chapter", value_name = "CHAPTER_ID")]
    pub chapters: Vec<i64>,
    /// 连已下载完成的章节也重新下载（默认跳过已下载完成的章节）。
    #[arg(long)]
    pub force: bool,
}

#[derive(Args, Debug)]
pub struct FavoritesArgs {
    #[command(subcommand)]
    pub command: FavoritesCommand,
}

#[derive(Subcommand, Debug)]
pub enum FavoritesCommand {
    /// 列出收藏夹内容。
    List {
        /// 收藏夹 ID（0 表示默认收藏夹）。
        #[arg(long, default_value_t = 0)]
        folder: i64,
        /// 页码（从 1 开始）。
        #[arg(long, default_value_t = 1)]
        page: i64,
        /// 排序方式。
        #[arg(long, value_enum, default_value_t = FavSortArg::FavoriteTime)]
        sort: FavSortArg,
        /// 以 JSON 输出结果。
        #[arg(long)]
        json: bool,
    },
    /// 下载整个收藏夹中所有漫画尚未下载的章节。
    Download,
}

#[derive(Args, Debug)]
pub struct ExportArgs {
    /// 漫画 ID（必须已下载到本地）。
    pub comic_id: i64,
    /// 导出格式。
    #[arg(long, value_enum, default_value_t = ExportFormatArg::Pdf)]
    pub format: ExportFormatArg,
    /// 只导出指定章节 ID（可重复）。不指定则导出全部已下载章节。
    #[arg(long = "chapter", value_name = "CHAPTER_ID")]
    pub chapters: Vec<i64>,
    /// 合并为单文件（pdf/epub：整部漫画一本，带章节目录）。
    #[arg(long)]
    pub merge: bool,
    /// EPUB 阅读方向（仅 epub）：rtl（默认，适合日系漫画）或 ltr。
    #[arg(long, value_enum)]
    pub epub_direction: Option<EpubDirectionArg>,
    /// EPUB 版式（仅 epub）：fixed 固定版式一页一图、reflow 流式适合长条、auto 按宽高比自动。
    #[arg(long, value_enum)]
    pub epub_layout: Option<EpubLayoutArg>,
    /// EPUB 把 WebP 转成 JPEG（仅 epub），提升旧阅读器兼容性。
    #[arg(long)]
    pub epub_jpeg: bool,
}

#[derive(Args, Debug)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCommand,
}

#[derive(Subcommand, Debug)]
pub enum ConfigCommand {
    /// 打印配置文件路径。
    Path,
    /// 打印当前配置（JSON，已隐去密码）。
    Show,
}

// ---- 与核心枚举互转的参数枚举 ----

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum FormatArg {
    Jpeg,
    Png,
    Webp,
}

impl From<FormatArg> for DownloadFormat {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Jpeg => DownloadFormat::Jpeg,
            FormatArg::Png => DownloadFormat::Png,
            FormatArg::Webp => DownloadFormat::Webp,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum ProxyModeArg {
    System,
    NoProxy,
    Custom,
}

impl From<ProxyModeArg> for ProxyMode {
    fn from(value: ProxyModeArg) -> Self {
        match value {
            ProxyModeArg::System => ProxyMode::System,
            ProxyModeArg::NoProxy => ProxyMode::NoProxy,
            ProxyModeArg::Custom => ProxyMode::Custom,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum SortArg {
    Latest,
    View,
    Picture,
    Like,
}

impl From<SortArg> for SearchSort {
    fn from(value: SortArg) -> Self {
        match value {
            SortArg::Latest => SearchSort::Latest,
            SortArg::View => SearchSort::View,
            SortArg::Picture => SearchSort::Picture,
            SortArg::Like => SearchSort::Like,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum FavSortArg {
    FavoriteTime,
    UpdateTime,
}

impl From<FavSortArg> for FavoriteSort {
    fn from(value: FavSortArg) -> Self {
        match value {
            FavSortArg::FavoriteTime => FavoriteSort::FavoriteTime,
            FavSortArg::UpdateTime => FavoriteSort::UpdateTime,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormatArg {
    Pdf,
    Cbz,
    Epub,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum EpubDirectionArg {
    Rtl,
    Ltr,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum EpubLayoutArg {
    Fixed,
    Reflow,
    Auto,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn export_epub_format_does_not_conflict_with_global_options() {
        let cli = Cli::try_parse_from([
            "jmcomic-cli", "--data-dir", "/tmp/data", "export", "102607", "--format", "epub",
        ])
        .expect("export --format must parse without aborting");
        let Command::Export(args) = cli.command else { panic!("expected export") };
        assert!(matches!(args.format, ExportFormatArg::Epub));
    }

    #[test]
    fn invalid_export_format_is_a_cli_error() {
        assert!(Cli::try_parse_from(["jmcomic-cli", "export", "102607", "--format", "bogus"]).is_err());
    }
}
