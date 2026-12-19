use std::{
    io::Cursor,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use bytes::Bytes;
use eyre::WrapErr;
use image::codecs::png;
use image::codecs::png::PngEncoder;
use image::{ImageFormat, RgbImage};
use tokio::{
    sync::{watch, SemaphorePermit},
    time::sleep,
};
use tracing::instrument;

use crate::{
    context::AppContext,
    downloader::{download_task::DownloadTask, download_task_state::DownloadTaskState},
    extensions::EyreReportToMessage,
    types::DownloadFormat,
    utils,
};

pub struct DownloadImgTask {
    app: Arc<AppContext>,
    download_task: Arc<DownloadTask>,
    url: String,
    index: usize,
    temp_download_dir: PathBuf,
    block_num: u32,
}

impl DownloadImgTask {
    pub fn new(
        download_task: Arc<DownloadTask>,
        url: String,
        index: usize,
        temp_download_dir: PathBuf,
        block_num: u32,
    ) -> Self {
        Self {
            app: download_task.app.clone(),
            download_task,
            url,
            index,
            temp_download_dir,
            block_num,
        }
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            index = self.index,
            url = self.url,
            comic_id = self.download_task.comic.id,
            comic_title = self.download_task.comic.name,
            chapter_id = self.download_task.chapter_info.chapter_id,
            chapter_title = self.download_task.chapter_info.chapter_title
        )
    )]
    pub async fn process(self) {
        let download_img_task = self.download_img();
        tokio::pin!(download_img_task);

        let mut state_receiver = self.download_task.state_sender.subscribe();
        state_receiver.mark_changed();

        let mut delete_receiver = self.download_task.delete_sender.subscribe();

        let mut permit = None;

        loop {
            let state_is_downloading = *state_receiver.borrow() == DownloadTaskState::Downloading;
            tokio::select! {
                () = &mut download_img_task, if state_is_downloading && permit.is_some() => break,

                control_flow = self.acquire_img_permit(&mut permit), if state_is_downloading && permit.is_none() => {
                    match control_flow {
                        ControlFlow::Continue(()) => {}
                        ControlFlow::Break(()) => break,
                    }
                }

                _ = state_receiver.changed() => {
                    match self.handle_state_change(&mut permit, &mut state_receiver).await {
                        ControlFlow::Continue(()) => {}
                        ControlFlow::Break(()) => break,
                    }
                }

                _ = delete_receiver.changed() => {
                    self.handle_delete_receiver_change(&mut permit).await;
                    return;
                }
            }
        }
    }

    #[instrument(level = "error", skip_all)]
    async fn download_img(&self) {
        let url = &self.url;

        let index_filename = format!("{:04}", self.index + 1);
        let download_format = self.download_task.download_format;
        let extension = download_format.extension();

        let user_format_path = self
            .temp_download_dir
            .join(format!("{index_filename}.{extension}"));
        let gif_path = self.temp_download_dir.join(format!("{index_filename}.gif"));

        if user_format_path.exists() || gif_path.exists() {
            self.download_task
                .downloaded_img_count
                .fetch_add(1, Ordering::Relaxed);

            self.download_task.emit_download_task_update_event();

            tracing::trace!("图片已存在，跳过下载");
            return;
        }

        tracing::trace!("开始下载图片");

        let (img_data, format) = match self.app.get_jm_client().get_img_data_and_format(url).await {
            Ok(data) => data,
            Err(err) => {
                let err_title = "下载图片失败";
                let message = err.to_message();
                tracing::error!(err_title, message);
                return;
            }
        };
        let img_data_len = img_data.len() as u64;

        tracing::trace!("图片成功下载到内存");

        let save_path = if format == ImageFormat::Gif {
            gif_path
        } else {
            user_format_path
        };

        if let Err(err) = save_img(
            &self.download_task.image_writes,
            &save_path,
            download_format,
            self.block_num,
            img_data,
            format,
        )
        .await
        {
            let err_title = "保存图片失败";
            let message = err.to_message();
            tracing::error!(err_title, message);
            return;
        }

        tracing::trace!("图片成功保存到磁盘");

        self.app
            .get_download_manager()
            .byte_per_sec
            .fetch_add(img_data_len, Ordering::Relaxed);

        self.download_task
            .downloaded_img_count
            .fetch_add(1, Ordering::Relaxed);

        self.download_task.emit_download_task_update_event();

        let img_download_interval_sec = self.app.get_config().read().img_download_interval_sec;
        sleep(Duration::from_secs(img_download_interval_sec)).await;
    }

    #[instrument(level = "error", skip_all)]
    async fn acquire_img_permit<'a>(
        &'a self,
        permit: &mut Option<SemaphorePermit<'a>>,
    ) -> ControlFlow<()> {
        tracing::trace!("图片开始排队");

        *permit = match permit.take() {
            Some(permit) => Some(permit),
            None => match self
                .app
                .get_download_manager()
                .img_sem
                .acquire()
                .await
                .map_err(eyre::Report::from)
            {
                Ok(permit) => Some(permit),
                Err(err) => {
                    let err_title = "获取下载图片的permit失败";
                    let message = err.to_message();
                    tracing::error!(err_title, message);
                    return ControlFlow::Break(());
                }
            },
        };

        ControlFlow::Continue(())
    }

    #[instrument(level = "error", skip_all)]
    async fn handle_state_change<'a>(
        &'a self,
        permit: &mut Option<SemaphorePermit<'a>>,
        state_receiver: &mut watch::Receiver<DownloadTaskState>,
    ) -> ControlFlow<()> {
        let state = *state_receiver.borrow();
        if state == DownloadTaskState::Paused {
            sleep(Duration::from_millis(100)).await;
            tracing::trace!("图片暂停下载");
            if let Some(permit) = permit.take() {
                drop(permit);
            }
        } else if state == DownloadTaskState::Failed {
            sleep(Duration::from_millis(100)).await;
            tracing::trace!("图片取消下载");
            if let Some(permit) = permit.take() {
                drop(permit);
            }
        } else if state == DownloadTaskState::Cancelled {
            sleep(Duration::from_millis(100)).await;
            tracing::trace!("图片取消下载");
            if let Some(permit) = permit.take() {
                drop(permit);
            }
            return ControlFlow::Break(());
        }

        ControlFlow::Continue(())
    }

    #[instrument(level = "error", skip_all)]
    async fn handle_delete_receiver_change<'a>(&'a self, permit: &mut Option<SemaphorePermit<'a>>) {
        if permit.is_some() {
            sleep(Duration::from_millis(100)).await;
        }

        tracing::trace!("图片取消下载");
    }
}

pub fn calculate_block_num(scramble_id: i64, id: i64, filename: &str) -> u32 {
    if id < scramble_id {
        0
    } else if id < 268_850 {
        10
    } else {
        let x = if id < 421_926 { 10 } else { 8 };
        let s = format!("{id}{filename}");
        let s = utils::md5_hex(&s);
        let mut block_num = s.chars().last().unwrap() as u32;
        block_num %= x;
        block_num = block_num * 2 + 2;
        block_num
    }
}

#[instrument(
    level = "error",
    skip_all,
    fields(
        save_path = %save_path.display(),
        download_format = ?download_format,
        block_num = block_num,
        src_format = ?src_format
    )
)]
pub(crate) async fn save_img(
    image_writes: &super::image_writes::ImageWrites,
    save_path: &Path,
    download_format: DownloadFormat,
    block_num: u32,
    src_img_data: Bytes,
    src_format: ImageFormat,
) -> eyre::Result<()> {
    if src_format == ImageFormat::Gif {
        let save_path = save_path.to_path_buf();
        image_writes
            .run(move || {
                std::fs::write(&save_path, src_img_data)
                    .wrap_err(format!("保存图片`{}`失败", save_path.display()))
            })
            .await?;
        tracing::trace!("图片成功保存到磁盘");
        return Ok(());
    }

    let save_path = save_path.to_path_buf();
    let current_span = tracing::Span::current();
    let process_img = move || -> eyre::Result<()> {
        let _enter = current_span.enter();
        let mut src_img = image::load_from_memory(&src_img_data)
            .wrap_err("解码图片失败")?
            .to_rgb8();

        let dst_img = if block_num == 0 {
            src_img
        } else {
            if block_num > src_img.height() {
                return Err(eyre::eyre!("图片高度小于分块数，无法还原"));
            }
            stitch_img(&mut src_img, block_num)
        };

        let mut dst_img_data = Vec::new();
        match download_format {
            DownloadFormat::Jpeg => {
                dst_img.write_to(&mut Cursor::new(&mut dst_img_data), ImageFormat::Jpeg)?;
            }
            DownloadFormat::Png => {
                let encoder = PngEncoder::new_with_quality(
                    Cursor::new(&mut dst_img_data),
                    png::CompressionType::Best,
                    png::FilterType::default(),
                );
                dst_img.write_with_encoder(encoder)?;
            }
            DownloadFormat::Webp => {
                dst_img.write_to(&mut Cursor::new(&mut dst_img_data), ImageFormat::WebP)?;
            }
        }

        std::fs::write(&save_path, dst_img_data)
            .wrap_err(format!("保存图片`{}`失败", save_path.display()))?;
        Ok(())
    };

    let result = image_writes.run(process_img).await;
    tracing::trace!("图片成功保存到磁盘");
    result
}

fn stitch_img(src_img: &mut RgbImage, block_num: u32) -> RgbImage {
    let (width, height) = src_img.dimensions();
    let mut stitched_img = image::ImageBuffer::new(width, height);
    let remainder_height = height % block_num;
    for i in 0..block_num {
        let mut block_height = height / block_num;
        let src_img_y_start = height - (block_height * (i + 1)) - remainder_height;
        let mut dst_img_y_start = block_height * i;
        if i == 0 {
            block_height += remainder_height;
        } else {
            dst_img_y_start += remainder_height;
        }

        for y in 0..block_height {
            let src_y = src_img_y_start + y;
            let dst_y = dst_img_y_start + y;
            for x in 0..width {
                stitched_img.put_pixel(x, dst_y, *src_img.get_pixel(x, src_y));
            }
        }
    }

    stitched_img
}

#[cfg(test)]
mod tests {
    use super::{calculate_block_num, stitch_img};
    use image::RgbImage;

    /// 构造每行颜色都不同的测试图，便于检测行错位。
    fn distinct_rows(width: u32, height: u32) -> RgbImage {
        let mut img = RgbImage::new(width, height);
        for y in 0..height {
            #[allow(clippy::cast_possible_truncation)]
            let pixel = image::Rgb([(y % 256) as u8, ((y / 256) % 256) as u8, 0]);
            for x in 0..width {
                img.put_pixel(x, y, pixel);
            }
        }
        img
    }

    /// `stitch_img` 的逆变换：把正常图按分块“打乱”，模拟 JM 下发的乱序图。
    /// 即把 `stitch_img` 里 `stitched[dst] = src[src]` 的赋值方向反过来：
    /// `scrambled[src] = orig[dst]`，这样 `stitch_img(scrambled)` 应当还原出 `orig`。
    fn scramble(orig: &RgbImage, block_num: u32) -> RgbImage {
        let (width, height) = orig.dimensions();
        let mut scrambled = RgbImage::new(width, height);
        let remainder_height = height % block_num;
        for i in 0..block_num {
            let mut block_height = height / block_num;
            let src_img_y_start = height - (block_height * (i + 1)) - remainder_height;
            let mut dst_img_y_start = block_height * i;
            if i == 0 {
                block_height += remainder_height;
            } else {
                dst_img_y_start += remainder_height;
            }
            for y in 0..block_height {
                let src_y = src_img_y_start + y;
                let dst_y = dst_img_y_start + y;
                for x in 0..width {
                    scrambled.put_pixel(x, src_y, *orig.get_pixel(x, dst_y));
                }
            }
        }
        scrambled
    }

    #[test]
    fn stitch_img_restores_scrambled_image_without_misordering() {
        // 覆盖高度能整除分块数、以及带余数两种情况，还有不同的分块数。
        for (width, height, block_num) in [(4_u32, 20_u32, 5_u32), (3, 23, 5), (2, 30, 8), (5, 47, 10)] {
            let orig = distinct_rows(width, height);
            let mut scrambled = scramble(&orig, block_num);
            // 打乱后必须与原图不同，否则这个测试就是空转
            assert_ne!(scrambled, orig, "block_num={block_num} height={height} 未真正打乱");
            let restored = stitch_img(&mut scrambled, block_num);
            assert_eq!(restored, orig, "block_num={block_num} height={height} 还原后与原图不一致");
        }
    }

    #[test]
    fn calculate_block_num_is_zero_before_scramble_id_and_stable() {
        // id 小于 scramble_id 时不分块（block_num=0），即不需要还原
        assert_eq!(calculate_block_num(220_980, 100_000, "00001.jpg"), 0);
        // 固定输入下分块数稳定且在合理范围（偶数、2..=20）
        let block_num = calculate_block_num(220_980, 500_000, "00001.jpg");
        // 构造上保证是偶数（block_num * 2 + 2），且在 2..=20 范围内
        assert!((2..=20).contains(&block_num), "block_num={block_num}");
        assert_eq!(block_num, calculate_block_num(220_980, 500_000, "00001.jpg"));
    }
}
