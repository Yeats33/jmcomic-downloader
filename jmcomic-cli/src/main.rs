//! 禁漫天堂下载器命令行版入口。
//!
//! 复用 `jmcomic-core`（与桌面版同一套下载/拼图还原/导出核心），不依赖
//! Tauri/WebView/GTK，可在无头 Linux 服务器上直接运行。

mod cli;
mod commands;
mod progress;
mod runtime;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command, GlobalOpts};

fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging(&cli.global);
    jmcomic_core::install_custom_eyre_handler().ok();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("错误：创建运行时失败：{err}");
            return ExitCode::FAILURE;
        }
    };

    match runtime.block_on(dispatch(&cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // eyre 错误链输出到 stderr；stdout 只放正常结果，方便脚本解析。
            eprintln!("错误：{err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn dispatch(cli: &Cli) -> eyre::Result<()> {
    let global = &cli.global;
    match &cli.command {
        Command::Login(args) => commands::login(global, args).await,
        Command::Search(args) => commands::search(global, args).await,
        Command::Info(args) => commands::info(global, args).await,
        Command::Download(args) => commands::download(global, args).await,
        Command::Favorites(args) => commands::favorites(global, &args.command).await,
        Command::Export(args) => commands::export(global, args).await,
        Command::Config(args) => commands::config(global, &args.command),
    }
}

/// 日志输出到 stderr，默认只显示本程序的 info 级别，依赖库降到 warn。
/// 可用 --log-level 或 RUST_LOG 覆盖。
fn init_logging(global: &GlobalOpts) {
    use tracing_subscriber::{fmt, EnvFilter};

    let level = global.log_level.as_deref().unwrap_or("info");
    let filter = std::env::var("RUST_LOG").map_or_else(
        |_| EnvFilter::new(format!("warn,jmcomic_cli={level},jmcomic_core={level}")),
        EnvFilter::new,
    );

    fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .compact()
        .init();
}
