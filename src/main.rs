mod api;
mod auth;
mod demo;
mod download;
mod parse;
mod server;

use anyhow::{Result, ensure};
use api::Api;
use clap::{Parser, Subcommand};
use download::Batch;
use serde_json::{Value, json};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(name = "xxt", version, about = "学习通学生端只读 CLI 和 MCP")]
struct Cli {
    /// 离线演示，不读取会话。
    #[arg(long, global = true)]
    demo: bool,
    /// 以 JSON 输出。
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}
#[derive(clap::Args)]
struct Save {
    /// 预览，不写入文件。
    #[arg(long)]
    dry_run: bool,
    #[arg(long, default_value = "downloads")]
    dir: PathBuf,
    #[arg(long, default_value_t = 20)]
    max_files: usize,
}
impl Save {
    fn output(&self) -> Option<&std::path::Path> {
        (!self.dry_run).then_some(self.dir.as_path())
    }
}

#[derive(Subcommand)]
enum Command {
    /// 登录并在本机保存学习通会话。
    Login,
    /// 列出我学的课程。
    Courses,
    /// 查看课程作业；--full 逐份获取正文及附件名。
    HwLs {
        course: String,
        #[arg(long)]
        full: bool,
    },
    /// 查看指定作业题干，序号从 1 开始。
    HwInfo { course: String, index: usize },
    /// 下载作业题干中的教师附件，指定序号或 --all。
    HwDownload {
        course: String,
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        index: Option<usize>,
        #[arg(long)]
        all: bool,
        #[command(flatten)]
        save: Save,
    },
    /// 查看或搜索课程资料，--depth 0 只查根目录。
    Materials {
        course: String,
        #[arg(long, short)]
        keyword: Option<String>,
        #[arg(long, default_value_t = 2)]
        depth: u8,
    },
    /// 按资料 ID、文件名关键词或 --all 下载资料。
    #[command(group=clap::ArgGroup::new("scope").required(true).args(["material","keyword","all"]))]
    Download {
        course: String,
        #[arg(long, visible_alias = "id")]
        material: Option<String>,
        #[arg(long, short)]
        keyword: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_t = 2)]
        depth: u8,
        #[command(flatten)]
        save: Save,
    },
    /// 启动 MCP stdio 服务器。
    Mcp,
}

async fn execute(cmd: Command, demo: bool, interactive: bool) -> Result<Value> {
    if matches!(cmd, Command::Login) {
        ensure!(!demo, "离线模式不登录");
        auth::login(interactive).await?;
        return Ok(json!({"message":"学习通登录成功，已保存本机会话"}));
    }
    let api = Api::new(demo)?;
    Ok(match cmd {
        Command::Courses => json!({"items":api.courses().await?}),
        Command::HwLs { course, full } => {
            let c = api.course(&course).await?;
            json!({"course":c,"items":api.homework(&c,None,full).await?})
        }
        Command::HwInfo { course, index } => {
            let c = api.course(&course).await?;
            let tasks = api.homework(&c, Some(index), true).await?;
            json!(&tasks[0])
        }
        Command::Materials {
            course,
            keyword,
            depth,
        } => {
            let c = api.course(&course).await?;
            json!({"course":c,"items":api.materials(&c,depth,keyword.as_deref()).await?})
        }
        Command::HwDownload {
            course,
            index,
            save,
            ..
        } => {
            let mut batch = Batch::new(&api, save.output(), save.max_files)?;
            let c = api.course(&course).await?;
            batch.tasks(&api.homework(&c, index, true).await?).await;
            json!(batch.report)
        }
        Command::Download {
            course,
            material,
            keyword,
            depth,
            save,
            ..
        } => {
            ensure!(
                keyword.as_ref().is_none_or(|s| !s.trim().is_empty()),
                "请输入非空关键词"
            );
            let mut batch = Batch::new(&api, save.output(), save.max_files)?;
            let c = api.course(&course).await?;
            let files = api.materials(&c, depth, keyword.as_deref()).await?;
            batch.materials(&c, &files, material.as_deref()).await?;
            json!(batch.report)
        }
        Command::Mcp | Command::Login => unreachable!(),
    })
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}
fn print_row(row: &Value) {
    let s = |k: &str| clean(row[k].as_str().unwrap_or(""));
    if let Some(index) = row["index"].as_u64() {
        println!("{index:>2}. {} · {}", s("title"), s("status"));
        if let Some(err) = row["error"].as_str() {
            println!("    详情失败：{}", clean(err))
        }
        if let Some(d) = row.get("detail") {
            println!("    {}", clean(d["info"].as_str().unwrap_or("")));
            let body = d["description"].as_str().unwrap_or("");
            if body.is_empty() {
                println!("    详情页未提供可识别的题干文字。")
            }
            for line in body.lines() {
                println!("    {}", clean(line))
            }
            if let Some(files) = d["attachments"].as_array() {
                for file in files {
                    println!("    附件：{}", clean(file["name"].as_str().unwrap_or("")));
                }
            }
        }
    } else if row.get("clazzid").is_some() {
        println!(
            "{} · {} · 班级 ID {}",
            s("name"),
            s("teacher"),
            s("clazzid")
        );
    } else if row.get("data_id").is_some() {
        let tag = if row["kind"] == "afolder" {
            "目录"
        } else if row["downloadable"] == true {
            "可下载"
        } else {
            "未提供下载"
        };
        println!("[{}] {}{} · {}", s("data_id"), s("folder"), s("name"), tag);
    } else if row.get("message").is_some() {
        println!("{}", s("message"))
    } else {
        println!(
            "{} · {} · {} {}",
            s("status"),
            s("source"),
            s("name"),
            s("reason")
        )
    }
}
async fn run() -> Result<u8> {
    let cli = Cli::parse();
    if matches!(cli.command, Command::Mcp) {
        server::run(cli.demo).await?;
        return Ok(0);
    }
    let result = execute(cli.command, cli.demo, true).await?;
    let rows = result["items"].as_array();
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&result)?)
    } else {
        if cli.demo {
            println!("离线演示 · 示例数据")
        }
        if let Some(rows) = rows {
            if rows.is_empty() {
                println!("没有匹配的记录。")
            }
            for row in rows {
                print_row(row)
            }
        } else {
            print_row(&result)
        }
        if result["limited"] == true {
            println!("已达到文件数量上限；可用 --max-files 调整。")
        }
    }
    Ok(
        if rows.is_some_and(|xs| {
            xs.iter()
                .any(|x| x.get("error").is_some() || x["status"] == "failed")
        }) {
            3
        } else {
            0
        },
    )
}
#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("错误：{}", clean(&e.to_string()));
            ExitCode::FAILURE
        }
    }
}
