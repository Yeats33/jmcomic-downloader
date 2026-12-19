//! 下载进度显示与完成判断。
//!
//! 通过订阅核心的 [`AppEvent`] 事件流来跟踪每个章节的状态：
//! - TTY 下用回车刷新单行“下载中 x/y”；
//! - 非 TTY（cron/systemd）下逐行输出纯文本进度（开始 / 每 25% / 完成 / 失败），
//!   方便记日志，不刷屏。

use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;

use jmcomic_core::downloader::download_task_state::DownloadTaskState;
use jmcomic_core::events::DownloadEvent;
use jmcomic_core::AppEvent;
use tokio::sync::mpsc::UnboundedReceiver;

/// 一批下载的结果。
pub struct DownloadOutcome {
    pub completed: Vec<i64>,
    pub failed: Vec<i64>,
}

/// 等待一批目标章节全部到达终态（完成/失败/取消）。
///
/// `targets` 是 `(chapter_id, 章节标题)` 列表；只跟踪这些章节的事件。
pub async fn wait_for_downloads(
    mut receiver: UnboundedReceiver<AppEvent>,
    targets: &[(i64, String)],
) -> DownloadOutcome {
    let titles: HashMap<i64, String> = targets.iter().cloned().collect();
    let mut pending: HashSet<i64> = targets.iter().map(|(id, _)| *id).collect();
    let total = pending.len();

    let mut completed = Vec::new();
    let mut failed = Vec::new();
    let mut announced: HashSet<i64> = HashSet::new();
    let mut last_bucket: HashMap<i64, u32> = HashMap::new();
    let is_tty = std::io::stderr().is_terminal();

    while !pending.is_empty() {
        let Some(event) = receiver.recv().await else {
            break;
        };
        let AppEvent::Download(DownloadEvent::TaskUpdate {
            chapter_id,
            state,
            downloaded_img_count,
            total_img_count,
        }) = event
        else {
            continue;
        };
        if !pending.contains(&chapter_id) {
            continue;
        }
        let title = titles.get(&chapter_id).map_or("", String::as_str);

        match state {
            DownloadTaskState::Completed => {
                pending.remove(&chapter_id);
                completed.push(chapter_id);
                if is_tty {
                    eprint!("\r\x1b[K");
                }
                let done = total - pending.len();
                println!(
                    "[{done}/{total}] 完成  章节 {chapter_id} {title}（{downloaded_img_count}/{total_img_count} 张）"
                );
            }
            DownloadTaskState::Failed | DownloadTaskState::Cancelled => {
                pending.remove(&chapter_id);
                failed.push(chapter_id);
                if is_tty {
                    eprint!("\r\x1b[K");
                }
                let done = total - pending.len();
                let word = if matches!(state, DownloadTaskState::Cancelled) {
                    "取消"
                } else {
                    "失败"
                };
                println!(
                    "[{done}/{total}] {word}  章节 {chapter_id} {title}（{downloaded_img_count}/{total_img_count} 张）"
                );
            }
            DownloadTaskState::Downloading => {
                if total_img_count == 0 {
                    continue;
                }
                if announced.insert(chapter_id) {
                    println!("开始  章节 {chapter_id} {title}（共 {total_img_count} 张）");
                }
                if is_tty {
                    eprint!(
                        "\r\x1b[K下载中 章节 {chapter_id} {downloaded_img_count}/{total_img_count}"
                    );
                } else {
                    // 非 TTY：每跨过 25% 打一行，避免每张图都刷屏
                    let bucket = downloaded_img_count.saturating_mul(4) / total_img_count.max(1);
                    if last_bucket.get(&chapter_id).copied().unwrap_or(0) < bucket && bucket < 4 {
                        last_bucket.insert(chapter_id, bucket);
                        println!(
                            "  …  章节 {chapter_id} {downloaded_img_count}/{total_img_count}（{}%）",
                            bucket * 25
                        );
                    }
                }
            }
            DownloadTaskState::Pending | DownloadTaskState::Paused => {}
        }
    }

    DownloadOutcome { completed, failed }
}
