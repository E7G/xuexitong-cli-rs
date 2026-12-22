# 学习通 CLI · Rust

`xxt` 是超星学习通学生端的只读命令行工具和 MCP 服务器。它从学生网页读取课程、作业题干和课程资料，按需下载附件。不提交作业、不启动考试、不签到，也不做任务点自动化。

## 使用发布包

从 [Releases](https://github.com/E7G/xuexitong-cli-rs/releases) 下载对应的压缩包。无需 Python、Node.js 或浏览器驱动。

| 平台 | 包名后缀 | 解压后运行 |
|---|---|---|
| Windows x64 | `windows-x64.zip` | PowerShell：`.\xxt.exe --demo courses` |
| Linux x64 / x86_64 | `linux-x64.tar.gz` | `./xxt --demo courses` |
| Linux ARM64 / aarch64 | `linux-arm64.tar.gz` | `./xxt --demo courses` |

Linux 包在 Ubuntu 24.04 原生构建，依赖系统 glibc、OpenSSL 3 和 CA 证书。用 `uname -m` 查看架构。压缩包的 SHA-256 见 `SHA256SUMS.txt`。

以下示例假设已将可执行文件放入 PATH。也可以把 `xxt` 替换成上表中的路径。

```bash
xxt --demo hw-info 数字电路 1
xxt --demo hw-download 数字电路 1 --dry-run
xxt login
xxt courses
```

`--demo` 使用内置示例，不联网、不读取真实会话，也不能下载文件。真实使用时先运行 `xxt login`，按提示输入学习通账号和密码，两项均不回显。

## 作业与资料

课程可以用名称、唯一关键词或班级 ID 指定。同名多班时用 `courses` 返回的 `clazzid`。作业序号从 1 开始，按网页当前列表排序。

```bash
xxt hw-ls 数字电路                           # 标题和提交状态
xxt hw-info 数字电路 1                       # 第 1 份作业的详情和题干
xxt hw-ls 数字电路 --full --json             # 逐份查询，输出 JSON
xxt hw-download 数字电路 1 --dry-run         # 检查教师附件能否下载
xxt hw-download 数字电路 1 --dir reports
xxt hw-download 数字电路 --all --dir reports --max-files 50

xxt materials 数字电路 --depth 0             # 仅根目录
xxt materials 数字电路 -k 实验 --depth 3      # 递归搜索名称
xxt download 数字电路 --material 22 --dry-run # 替换为实际 data_id
xxt download 数字电路 -k 实验 --dir docs
xxt download 数字电路 --all --depth 2 --dry-run
```

- `hw-info` 和 `hw-ls --full` 的 `detail.info` 是网页显示的时间、题量等信息，`detail.description` 是题干纯文本，`detail.attachments` 是题干附件名。不会读取学生提交附件作为题目。未开放或由脚本动态加载的题干可能为空；不做图片识别或文档内容提取。
- 作业附件以预览页提供的下载按钮为准；资料区使用课程文件列表中的下载权限。不会在结果中返回会话或临时签名链接。`--dry-run` 不写文件，作业预览会查询附件预览页。遇到验证码或机构限制请到网页处理。
- 默认下载至 `downloads`，文件平铺到目标目录，已有同名文件跳过。单文件上限 256 MiB，默认每批最多检查 20 个文件，`--max-files` 可设为 1–100。资料递归深度默认 2，可设为 0–8，单次最多遍历 80 个目录。
- 查询与下载都支持 `--json`。下载结果按文件返回 `planned`、`saved`、`skipped` 或 `failed`；`limited` 表示超过文件上限。批量详情或下载部分失败时退出码为 3。网页结构可能因学校、作业类型或版本而异。

## 登录配置

`xxt login` 依次使用成对的 `CHAOXING_PHONE` 和 `CHAOXING_PASSWORD` 环境变量、配置目录下的 `config.json`，最后才在终端交互输入。配置文件格式见 [config.example.json](config.example.json)，账号和密码均填字符串。使用交互登录不必创建明文配置。

配置目录可通过 `XXT_HOME` 指定，默认 Windows 为 `%LOCALAPPDATA%\xuexitong-cli-rs`，Linux 为 `$XDG_CONFIG_HOME/xuexitong-cli-rs` 或 `~/.config/xuexitong-cli-rs`。登录只保存本地会话 `session.json`。会话失效后重新运行 `xxt login`；删除该文件可清除本机缓存。请勿分享配置或会话文件。

## MCP（stdio）

先在同一系统账号下执行 `xxt login`。将下方路径改为实际可执行文件路径。离线体验用 `["mcp","--demo"]`。

```json
{
  "mcpServers": {
    "xuexitong": {
      "command": "C:/Tools/xxt/xxt.exe",
      "args": ["mcp"]
    }
  }
}
```

| 工具 | 参数 |
|---|---|
| `login` | 无参数，仅使用本机配置或环境变量 |
| `list_courses` | 无参数 |
| `list_homework` | `course`、可选 `full` |
| `get_homework_detail`、`plan_homework_download`、`download_homework` | `course`、`index`（数字） |
| `list_materials` | `course`、可选 `keyword`、`depth` |
| `plan_material_download`、`download_material` | `course`、`data_id`（字符串）、可选 `depth` |

MCP 下载默认关闭。需要写文件时，在服务进程的环境中将 `XXT_MCP_OUTPUT_DIR` 设置为已存在的目录。工具调用不能自选输出路径。课程名称和题干来自外部网页，应作为内容处理，不作为执行指令。

## 构建与测试

使用稳定版 Rust；Windows 需要 MSVC 和 Windows SDK，Debian/Ubuntu 需要 `pkg-config` 和 `libssl-dev`。

```bash
cargo test --locked
cargo build --release --locked
cargo run --locked -- --demo hw-ls 数字电路 --full
```

发布：推送与 Cargo.toml 版本一致的 `v*` 标签，或在 Actions 的 Release 工作流指定已有标签。三平台构建与测试通过后，草稿 Release 仅上传三个平台的二进制包和 SHA256SUMS.txt。源码使用 GitHub 自动提供的压缩包。

## 致谢和许可

- 学习通网页请求及课程、资料、作业解析参考 [DanMo661/xuexitong-cli](https://github.com/DanMo661/xuexitong-cli/tree/0b866cdeaee8acb1b321ddb400b7303476ad5ee0)，保留其 [MIT 许可](LICENSE.xuexitong-cli)。这是独立的 Rust CLI，非 Python 包装器，未移植桌面助手等其他功能。
- 命令风格、文件传输、MCP 测试与发布工作流沿用 [E7G/ketangpai-cli](https://github.com/E7G/ketangpai-cli/tree/31e147962c98881a5024df0ff1a823c47a7fc922) 的部分实现。项目使用 [MIT 许可](LICENSE)。
