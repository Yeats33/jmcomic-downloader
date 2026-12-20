<p align="center">
    <img src="https://github.com/user-attachments/assets/9d164ecc-e6ae-4e50-a497-b3ca79344ccf" style="align-self: center"/>
</p>

# 📚 禁漫天堂下载器

一个用于 18comic.vip 禁漫天堂 jmcomic 18comic 的多线程下载器，带图形界面，带收藏夹，**免费下载收费的漫画**，下载速度飞快。图形界面基于[Tauri](https://v2.tauri.app/start/)

> [!NOTE]
> 本仓库是基于 [lanyeeee/jmcomic-downloader](https://github.com/lanyeeee/jmcomic-downloader) 的独立 fork，并依据项目的 MIT License 继续维护。  
> 由于上游暂不维护阅读模式相关功能，这个 fork 会继续维护阅读模式及相关改动。

🔽 在[Release页面](https://github.com/Yeats33/jmcomic-downloader/releases)可以直接下载

**如果本项目对你有帮助，欢迎点个 Star⭐ 支持！你的支持是我持续更新维护的动力🙏**

# DeepSeek Harness 插件

本项目还提供独立的 **DSH 混合插件**：在 DSH 侧栏搜索漫画、查看章节和在线阅读，也可使用 AI 工具查询或下载单个章节。插件代码在 [`dsh-plugin` 分支](https://github.com/Yeats33/jmcomic-downloader/tree/dsh-plugin/dsh-plugin)，不会替换原有 Tauri 桌面应用。

- [下载 DSH 插件 v0.1.1](https://github.com/Yeats33/jmcomic-downloader/releases/tag/dsh-plugin-v0.1.1)，选择附件 `local-dsh-jmcomic-0.1.1.tgz`，在 DSH 插件管理器中安装并启用。搜索结果支持封面和分页，在线阅读支持左右方向键翻页。
- [安装配置和功能限制](https://github.com/Yeats33/jmcomic-downloader/blob/dsh-plugin/dsh-plugin/README.md)。当前版本针对 DSH **0.2.2-rc.1**；安装需要联网获取依赖。下载功能默认关闭，须先配置专用下载目录；AI 发起下载还需用户逐次审批。
- 插件目前不包含登录、收藏、本地阅读、导出及下载队列恢复，也不迁移桌面应用的数据。

# ⌨️ 命令行版（jmcomic-cli）

本项目还提供独立的 **命令行版**，给没有图形界面的 Linux 服务器用：复用桌面版同一套下载 / 拼图还原 / 导出核心，**不依赖 Tauri、WebView、GTK、WebKit，也不需要显示器**，在没有 X / Wayland 的环境里可直接运行。代码在 [`cli` 分支](https://github.com/Yeats33/jmcomic-downloader/tree/cli/jmcomic-cli)，与桌面版共享 `jmcomic-core`，桌面版行为不变。

> [!NOTE]
> 命令行版使用自己独立的配置与数据目录（默认 `~/.config/jmcomic-cli`），**不会**读写桌面版的配置和下载数据。

## 📦 安装

在 [Release 页面](https://github.com/Yeats33/jmcomic-downloader/releases) 下载对应架构的 **musl 静态包**（`cli-v*` 标签），解压即用，无需任何运行时依赖：

- `x86_64-unknown-linux-musl`：绝大多数 64 位 Linux 服务器
- `aarch64-unknown-linux-musl`：ARM64 服务器 / 设备（如树莓派、部分云主机）

```sh
tar -xzf jmcomic-cli_0.1.0_x86_64-unknown-linux-musl.tar.gz
cd jmcomic-cli_0.1.0_x86_64-unknown-linux-musl
./jmcomic-cli --help
```

也可以自行编译（需要 Rust，不需要 Node / pnpm / 任何 GUI 库）：

```sh
git clone https://github.com/Yeats33/jmcomic-downloader.git
cd jmcomic-downloader
git checkout cli
# 本地跑用系统 TLS 即可：
cargo build --release -p jmcomic-cli
# 想要跨发行版通用的静态包，用 rustls + musl：
cargo build --release -p jmcomic-cli --no-default-features --features tls-rustls --target x86_64-unknown-linux-musl
```

## 🚀 常用命令

```sh
# 搜索（支持分页与排序：latest/view/picture/like）
jmcomic-cli search 关键词 --page 1 --sort latest

# 查看漫画信息与章节列表
jmcomic-cli info 123456

# 下载整部漫画（默认跳过已下载完成的章节，可断点续下）
jmcomic-cli download 123456

# 只下载指定章节（--chapter 可重复）
jmcomic-cli download 123456 --chapter 100001 --chapter 100002

# 下载到指定目录、调并发、走代理
jmcomic-cli download 123456 -o /data/manga --chapter-concurrency 3 --img-concurrency 20 --proxy http://127.0.0.1:7890

# 导出已下载的漫画：pdf / cbz / epub
jmcomic-cli export 123456 --format pdf               # 每章一个 pdf
jmcomic-cli export 123456 --format pdf --merge        # 整部合成一个 pdf（带章节目录）
jmcomic-cli export 123456 --format epub --merge       # 整部合成一个 EPUB（带章节目录）
jmcomic-cli export 123456 --format epub --epub-layout auto --epub-direction rtl

# 一次性流程：使用独立目录搜索、查看详情、下载指定章节并导出 EPUB
jmcomic-cli --data-dir /tmp/jm-data --output /tmp/jm-books search "关键词"
# 对搜索结果逐项运行 info，比较总话数、版本标签、清晰度和汉化来源后再选 ID
jmcomic-cli --data-dir /tmp/jm-data --output /tmp/jm-books info 123456
jmcomic-cli --data-dir /tmp/jm-data --output /tmp/jm-books download 123456 --chapter 100001
jmcomic-cli --data-dir /tmp/jm-data --output /tmp/jm-books --export-dir /tmp/jm-export \
  export 123456 --format epub --chapter 100001 --epub-layout fixed

# 查看配置文件路径 / 当前配置（已隐去密码）
jmcomic-cli config path
jmcomic-cli config show
```

### 🔐 登录（收藏夹相关功能需要）

```sh
# 交互式之外，推荐用标准输入传密码，避免密码进入命令行历史或环境变量
echo '你的密码' | jmcomic-cli login --username 你的账号 --password-stdin

# 登录后账号信息保存在配置文件里，后续命令会自动登录
jmcomic-cli favorites list --folder 0 --page 1
jmcomic-cli favorites download          # 下载整个收藏夹中所有漫画尚未下载的章节
```

> [!WARNING]
> 配置文件 `config.json` 会保存明文账号密码，程序写入时会设为仅当前用户可读写（0600）。命令行版本身不会把账号、密码或 Cookie 打印到终端或日志。

## ⚙️ 配置

大部分设置既能写在配置文件里，也能用命令行参数或环境变量临时覆盖（优先级：命令行参数 > 环境变量 > 配置文件）：

| 命令行参数 | 环境变量 | 说明 |
| --- | --- | --- |
| `--data-dir` | `JMCOMIC_DATA_DIR` | 配置与运行数据目录（含 `config.json`、下载队列、日志），默认 `~/.config/jmcomic-cli` |
| `--output` / `-o` | `JMCOMIC_OUTPUT` | 下载输出目录 |
| `--export-dir` | `JMCOMIC_EXPORT_DIR` | 导出输出目录 |
| `--chapter-concurrency` | `JMCOMIC_CHAPTER_CONCURRENCY` | 章节并发数 |
| `--img-concurrency` | `JMCOMIC_IMG_CONCURRENCY` | 单章节内图片并发数 |
| `--image-format` | `JMCOMIC_FORMAT` | 下载时的图片保存格式（jpeg/png/webp） |
| `--proxy-mode` / `--proxy` | `JMCOMIC_PROXY_MODE` / `JMCOMIC_PROXY` | 代理模式 / 自定义代理 |
| `--username` | `JMCOMIC_USERNAME` | 账号 |
| `--password` | `JMCOMIC_PASSWORD` | 密码（更安全的方式是 `login --password-stdin`） |
| `--log-level` | `RUST_LOG` | 日志级别（error/warn/info/debug/trace，默认 info） |

下载队列同样保存在数据目录的 `download-queue.json`，中断后重新运行会续下未完成的章节。

`export` 子命令的 `--format` 仅指定导出格式。下载图片格式使用全局 `--image-format`，避免两个选项产生歧义。每次命令完成后退出，适合 cron 或 systemd timer 按需唤醒。遇到失败时保留 stderr 和退出码，重点检查 `搜索失败`、`获取漫画信息失败`、`CDN 图片请求失败` 或 `CDN 图片重试请求失败`，切换 `--proxy-mode` 或稍后有限重试，切勿把非零退出当成成功。

只有明确指定 `--merge` 才会把已下载章节合并为一本 EPUB/PDF，主标题使用作品原名，章节标题进入目录和章节元数据。单话作品的导出标题也只使用作品原名。不要依据文件名推断官方册次关系，先用详情中的原始标题、作者、章节和版本字段比较。官方出版物明确分册时保留独立书名。制作前可筛选完整、高画质、汉化版本，并人工复核明显广告页和重复推广页。

## 🖥️ 无头服务器上定时追更

命令行版适合按需唤醒：每次搜索、信息查询、下载或导出都是一次性命令，完成后正常退出，不自行启动常驻 daemon。非 TTY（如 cron / systemd timer）环境下逐行输出纯文本进度方便记日志；失败时退出码非零；正常结果走标准输出、日志走标准错误。

**cron 示例**（每天凌晨 3 点更新某几部漫画）：

```sh
# crontab -e
0 3 * * * /usr/local/bin/jmcomic-cli -o /data/manga download 123456 >> /var/log/jmcomic.log 2>&1
```

**systemd service + timer 示例**（timer 定时唤醒一次 CLI）：

```ini
# /etc/systemd/system/jmcomic-update.service
[Unit]
Description=jmcomic 追更
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
Environment=JMCOMIC_OUTPUT=/data/manga
# 收藏夹追更需要登录：用凭据文件而非在此写明文
EnvironmentFile=/etc/jmcomic-cli.env
ExecStart=/usr/local/bin/jmcomic-cli favorites download
```

```ini
# /etc/systemd/system/jmcomic-update.timer
[Unit]
Description=每天定时 jmcomic 追更

[Timer]
OnCalendar=*-*-* 03:00:00
Persistent=true

[Install]
WantedBy=timers.target
```

```sh
# /etc/jmcomic-cli.env（权限设为 600）
JMCOMIC_USERNAME=你的账号
JMCOMIC_PASSWORD=你的密码
```

```sh
sudo chmod 600 /etc/jmcomic-cli.env
sudo systemctl enable --now jmcomic-update.timer
```

# 🖥️ 图形界面

![image](https://github.com/user-attachments/assets/2ec6e5f9-a211-4325-8671-0a15f4bcba6c)

# 📖 使用方法

#### 🚀 不使用收藏夹

1. **不需要登录**，直接使用`漫画搜索`，选择要下载的漫画，点击后进入`章节详情`
2. 在`章节详情`勾选要下载的章节，点击`下载勾选章节`按钮开始下载
3. 下载完成后点击`打开下载目录`按钮查看结果

#### ⭐ 使用收藏夹

1. 点击`账号登录`按钮完成登录
2. 使用`漫画收藏`，选择要下载的漫画，点击后进入`章节详情`
3. 在`章节详情`勾选要下载的章节，点击`下载勾选章节`按钮开始下载
4. 下载完成后点击`打开下载目录`按钮查看结果

📹 下面的视频是完整使用流程，**没有H内容，请放心观看**

https://github.com/user-attachments/assets/46096bd9-1fde-4474-b297-0f4389dbe770

# ❓ 常见问题

- 如果你在使用这个 fork 时遇到问题，请前往[Issues 页面](https://github.com/Yeats33/jmcomic-downloader/issues)反馈
- 如果你想查看上游项目沉淀的历史讨论，请前往[上游仓库](https://github.com/lanyeeee/jmcomic-downloader)

# 📚 哔咔漫画下载器

[![picacomic-downloader](https://github-readme-stats-fast.vercel.app/api/pin/?username=lanyeeee&repo=picacomic-downloader)](https://github.com/lanyeeee/picacomic-downloader)

# ⚠️ 关于被杀毒软件误判为病毒

对于个人开发者来说，这个问题几乎是无解的(~~需要购买数字证书给软件签名，甚至给杀毒软件交保护费~~)  
我能想到的解决办法只有：

1. 根据下面的**如何构建(build)**，自行编译
2. 希望你相信我的承诺，我承诺你在[Release页面](https://github.com/Yeats33/jmcomic-downloader/releases)下载到的所有东西都是安全的。切勿轻信他人分享的文件，请**仅**在[Release页面](https://github.com/Yeats33/jmcomic-downloader/releases)下载。任何不是从该页面下载的版本均可能**已被篡改**并**真的包含病毒**(而非误报)，包括但不限于`网盘`、`通过邮箱或社交软件分享`、`issue或discussion里的文件`、`其他fork(仓库)`、`其他网站`

# 在线阅读

在章节详情中选择「在线阅读」，点击章节即可开始。图片逐页通过网络分块传输，支持翻页、章节切换、缩放和失败重试，无需创建下载任务。

阅读器只在内存中保留当前页及相邻页；关闭或切换章节会取消旧请求并释放缓存。需要重排的图片会在一页接收完整后还原显示，GIF 保留动画。原有的本地阅读、下载和导出入口仍可使用。

# 阅读记录与本地库存

- 本地阅读和在线阅读都支持「单页 / 连续滚动」、输入页码跳转和缩放。
- 阅读进度自动保存，关闭或重启后，在「阅读记录」点击「继续阅读」返回原章节、页码和布局。最多保留 100 条记录，本地和在线模式分别记录；本地阅读恢复时无需联网。
- 「本地库存」支持搜索标题、作者、标签和漫画 ID，并可组合标签、下载完整度筛选，按标题、作者或章节数量排序。筛选作用于全部库存，再分页显示。
- 库存右键菜单的「删除选中项」只处理当前框选或右键选中的漫画；工具栏「删除库存」处理复选框勾选项。确认框会列出目标名称。

# 下载队列恢复

## 阅读与库存的新功能

- 本地阅读支持章节目录、上一章和下一章。两种阅读模式都可开启「自动下一章」：在最后一页继续向前翻页或滚到章节末尾时进入下一章；本地尚未下载的章节会禁用。
- 阅读器提供「适屏 / 适宽 / 适高」，缩放与布局按漫画保存，本地和在线共享。点击「设为默认」可供其他漫画使用，「使用默认」清除当前漫画的单独设置。
- 「收藏本页」保存多个页面书签。在「阅读记录 → 页面书签」打开或移除书签；「未读 / 在读 / 已读」可手动修改，也可用于库存筛选。
- 「页面总览」每批展示最多 8 页，点击缩略图跳转。在线预览顺序加载并缩小图片，复用正文会话；关闭后释放缩略图，当前传输结束后回收临时图片。
- 「更新库存」进入「更新追更」的预览流程：选择作品、检查更新、勾选章节后下载。在章节详情点击「追更此漫画」可长期跟踪；追更从加入时的章节列表开始，只显示新增且未下载的章节。「这些更新已阅」可清除已看到的更新。
- 下载任务的「优先下载」移到待下载顺序最前。顺序在重启后保留，已在下载的任务继续，暂停状态保持。
- 「库存体检」检查已下载章节的缺页、空文件和解码错误。旧库存建议开启联网核对总页数；离线无法确定尾页时会明确提示。可选择异常页修复，正常图片保持原样，原异常文件留作隐藏备份。修复需要网络，仍有下载任务的章节需先取消任务。

下载任务自动保存在应用数据目录的 `download-queue.json` 中。重启后，原先排队或下载中的任务继续排队，暂停的任务保持暂停，失败任务保留供手动继续；已完成或取消的任务不会重新启动。恢复使用任务创建时的目录和图片格式，并复用已下载的临时图片。

队列文件采用临时文件写入后替换，保存失败会报错；无法解析的原文件会保留。阅读记录保存在应用 WebView 的本地存储中。更新应用时保留应用数据即可继续使用这些记录。

# 开发验证

```sh
pnpm test                    # 需要 Bun；阅读状态、库存筛选等单元测试
pnpm test:e2e                # 使用本机 Chrome 的浏览器回归测试
pnpm build
cd src-tauri
cargo test --offline --lib   # 包含队列文件恢复测试，并重新生成 TypeScript 绑定
cargo clippy --offline --all-targets -- -D warnings
```

浏览器测试使用模拟 IPC 和生成的测试图片，不访问真实漫画服务。CI 环境需先执行 `pnpm exec playwright install chromium`；首次 Rust 构建尚未缓存依赖时，去掉 `--offline`。

# 🛠️ 如何构建(build)

构建非常简单，一共就3条命令  
~~前提是你已经安装了Rust、Node、pnpm~~

#### 📋 前提

- [Rust](https://www.rust-lang.org/tools/install)
- [Node](https://nodejs.org/en)
- [pnpm](https://pnpm.io/installation)

#### 📝 步骤

#### 1. 克隆本仓库

```
git clone https://github.com/Yeats33/jmcomic-downloader.git
```

#### 2.安装依赖

```
cd jmcomic-downloader
pnpm install
```

#### 3.构建(build)

```
pnpm tauri build
```

# 🤝 提交PR

**如果你要给这个 fork 提交 PR，请提交至`main`分支**

**如果想新加一个功能，请先开个`issue`讨论一下，避免无效工作**

如果你想把改动贡献回上游仓库，请遵循上游仓库自己的分支与提交流程。  
其他情况的 PR 欢迎直接提交，比如：

1. 🔧 对原有功能的改进
2. 🐛 修复BUG
3. ⚡ 使用更轻量的库实现原有功能
4. 📝 修订文档
5. ⬆️ 升级、更新依赖的PR也会被接受

# ⚠️ 免责声明

- 本工具仅作学习、研究、交流使用，使用本工具的用户应自行承担风险
- 作者不对使用本工具导致的任何损失、法律纠纷或其他后果负责
- 作者不对用户使用本工具的行为负责，包括但不限于用户违反法律或任何第三方权益的行为

# 💬 其他

任何使用中遇到的问题、任何希望添加的功能，都欢迎提交issue或开discussion交流，我会尽力解决
