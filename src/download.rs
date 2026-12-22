use crate::{
    api::Api,
    auth,
    parse::{self, Attachment, Course, Material, Task},
};
use anyhow::{Result, anyhow, bail, ensure};
use reqwest::Client;
use serde::Serialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

const MAX_BYTES: u64 = 256 * 1024 * 1024;
const WEB: &str = "https://pan-yz.cldisk.com";
fn allowed(u: &Url) -> bool {
    u.scheme() == "https"
        && u.port_or_known_default() == Some(443)
        && u.username().is_empty()
        && u.password().is_none()
        && u.domain()
            .is_some_and(|h| h.ends_with(".cldisk.com") || h.ends_with(".chaoxing.com"))
}

#[derive(Serialize)]
pub struct Report {
    pub items: Vec<Outcome>,
    pub limited: bool,
}
#[derive(Serialize)]
pub struct Outcome {
    pub source: String,
    pub name: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}
enum Source<'a> {
    Homework(&'a Attachment),
    Material(&'a Course, &'a Material),
}
impl Source<'_> {
    async fn url(&self, api: &Api, plan: bool) -> Result<Option<Url>> {
        let u = match self {
            Self::Homework(file) => {
                let Some(id) = &file.object_id else {
                    return Ok(None);
                };
                if api.demo {
                    return Ok(Some(Url::parse("https://d0.cldisk.com/demo")?));
                }
                let u = Url::parse_with_params(
                    "https://mooc1.chaoxing.com/mooc-ans/ueditorupload/read",
                    [("objectId", id), ("fileOriName", &file.name)],
                )?;
                // Only accept a download button provided by the student preview.
                let res = api
                    .client
                    .post(u)
                    .send()
                    .await
                    .map_err(|_| anyhow!("无法读取作业附件预览"))?;
                let page = auth::read_html(res).await?;
                let Some(link) = parse::download_link(&page) else {
                    return Ok(None);
                };
                link
            }
            Self::Material(c, file) => {
                if !file.downloadable {
                    return Ok(None);
                }
                let u = Url::parse_with_params(
                    "https://mooc1.chaoxing.com/coursedata/downloadData",
                    [
                        ("dataId", file.data_id.as_str()),
                        ("classId", &c.clazzid),
                        ("cpi", &c.cpi),
                        ("courseId", &c.courseid),
                        ("ut", "s"),
                    ],
                )?;
                if plan {
                    return Ok(Some(u));
                }
                let r = api
                    .client
                    .get(u)
                    .send()
                    .await
                    .map_err(|_| anyhow!("获取资料下载地址失败"))?;
                ensure!(
                    r.status().is_redirection(),
                    "未获取到资料下载地址，请检查网页权限"
                );
                auth::redirect(r.url(), &r)?
            }
        };
        ensure!(
            allowed(&u)
                && !u.path().contains("antispider")
                && u.domain() != Some("passport2.chaoxing.com"),
            "需要网页验证或不支持此下载地址"
        );
        Ok(Some(u))
    }
}

pub struct Batch<'a> {
    api: &'a Api,
    output: Option<&'a Path>,
    left: usize,
    http: Client,
    pub report: Report,
}
impl<'a> Batch<'a> {
    pub fn new(api: &'a Api, output: Option<&'a Path>, max_files: usize) -> Result<Self> {
        ensure!(!api.demo || output.is_none(), "演示模式仅支持 --dry-run");
        ensure!((1..=100).contains(&max_files), "最大文件数应为 1–100");
        // The separate CDN client never receives login cookies.
        Ok(Self {
            api,
            output,
            left: max_files,
            http: create_http()?,
            report: Report {
                items: vec![],
                limited: false,
            },
        })
    }
    fn note(&mut self, source: &str, status: &'static str, reason: &str) {
        self.report.items.push(Outcome {
            source: source.into(),
            name: String::new(),
            status,
            reason: Some(reason.to_string()),
            path: None,
        });
    }
    pub async fn tasks(&mut self, tasks: &[Task]) {
        for t in tasks {
            if let Some(e) = &t.error {
                self.note(&t.title, "failed", e);
                continue;
            }
            if let Some(d) = &t.detail {
                if d.attachments.is_empty() {
                    self.note(&t.title, "skipped", "未发现题干附件")
                }
                for f in &d.attachments {
                    self.add(&t.title, &f.name, Source::Homework(f)).await
                }
            }
        }
    }
    pub async fn materials(
        &mut self,
        course: &Course,
        files: &[Material],
        id: Option<&str>,
    ) -> Result<()> {
        for f in files {
            if f.kind == "afolder" || id.is_some_and(|s| s != f.data_id) {
                continue;
            }
            self.add(
                &format!("{} / {}{}", course.name, f.folder, f.data_id),
                &f.name,
                Source::Material(course, f),
            )
            .await;
        }
        if id.is_some() && self.report.items.is_empty() {
            bail!("未找到文件 ID，请核对课程和目录深度")
        }
        Ok(())
    }
    async fn add(&mut self, label: &str, raw: &str, src: Source<'_>) {
        if self.left == 0 {
            self.report.limited = true;
            return;
        }
        self.left -= 1;
        let name = filename(raw);
        let mut item = Outcome {
            source: label.into(),
            name: name.clone(),
            status: "skipped",
            reason: None,
            path: None,
        };
        let run: Result<()> = async {
            if !self.api.demo {
                tokio::time::sleep(Duration::from_millis(300)).await
            }
            let Some(url) = src.url(self.api, self.output.is_none()).await? else {
                item.reason = Some("网页未提供可用的下载按钮".into());
                return Ok(());
            };
            if let Some(dir) = self.output {
                std::fs::create_dir_all(dir).map_err(|_| anyhow!("无法创建下载目录"))?;
                if transfer(&self.http, url, dir, &name).await? {
                    item.status = "saved";
                    item.path = Some(dir.join(name))
                } else {
                    item.reason = Some("同名文件已存在，未覆盖".into())
                }
            } else {
                item.status = "planned"
            }
            Ok(())
        }
        .await;
        if let Err(e) = run {
            item.status = "failed";
            item.reason = Some(e.to_string())
        }
        self.report.items.push(item)
    }
}

fn filename(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = leaf.chars().map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { '_' } else { c }).collect();
    let clean = clean.trim_matches([' ', '.']);
    let stem = clean
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    let name: String = clean
        .chars()
        .scan(0usize, |n, c| {
            *n += c.len_utf8();
            (*n <= 180).then_some(c)
        })
        .collect();
    let name = name.trim_end_matches([' ', '.']);
    if name.is_empty() {
        "attachment.bin".into()
    } else if reserved {
        format!("_{name}")
    } else {
        name.into()
    }
}

fn create_http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(auth::UA)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| anyhow!("无法初始化文件下载客户端。"))
}

async fn transfer(
    http: &reqwest::Client,
    mut u: Url,
    directory: &Path,
    name: &str,
) -> Result<bool> {
    let dest = directory.join(name);
    if dest.symlink_metadata().is_ok() {
        return Ok(false);
    }
    let mut count = 0;
    let mut response = loop {
        let res = http
            .get(u.clone())
            .header(reqwest::header::REFERER, format!("{WEB}/"))
            .send()
            .await
            .map_err(|_| anyhow!("连接文件下载服务失败或超时。"))?;
        if !res.status().is_redirection() {
            break res;
        }
        count += 1;
        if count > 5 {
            return Err(anyhow!("文件下载重定向过多。"));
        }
        u = res
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|s| s.to_str().ok())
            .and_then(|s| u.join(s).ok())
            .filter(allowed)
            .ok_or_else(|| anyhow!("文件下载跳转到了未支持的地址，请在网页下载。"))?;
    };
    if response.status() != reqwest::StatusCode::OK {
        return Err(anyhow!(format!(
            "文件下载返回 HTTP {}。",
            response.status().as_u16()
        )));
    }
    // reqwest reports the remaining body size; capture it before consuming the stream.
    let expected_bytes = response.content_length();
    if expected_bytes.is_some_and(|n| n > MAX_BYTES) {
        return Err(anyhow!("文件超过 256 MiB，请到网页下载。"));
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|s| s.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_attachment = response
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|s| s.to_str().ok())
        .is_some_and(|s| s.to_ascii_lowercase().starts_with("attachment"));
    if !is_attachment
        && (mime.is_empty()
            || mime.contains("html")
            || mime.contains("json")
            || mime.contains("application/xml")
            || mime.contains("text/xml"))
    {
        return Err(anyhow!("下载服务未返回可确认的附件，请到网页下载。"));
    }
    let mut temp = tempfile::NamedTempFile::new_in(directory)
        .map_err(|_| anyhow!("无法创建下载临时文件。"))?;
    let mut bytes = 0u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow!("下载中断，未保留临时文件。"))?
    {
        bytes += chunk.len() as u64;
        if bytes > MAX_BYTES {
            return Err(anyhow!("文件超过 256 MiB，请到网页下载。"));
        }
        temp.write_all(&chunk)
            .map_err(|_| anyhow!("无法写入本地文件。"))?;
    }
    if bytes == 0 || expected_bytes.is_some_and(|n| n != bytes) {
        return Err(anyhow!("下载回包为空或不完整。"));
    }
    match temp.persist_noclobber(&dest) {
        Ok(_) => Ok(true),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => Err(anyhow!("无法保存下载文件。")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_names() {
        assert_eq!(filename("../../NUL.txt"), "_NUL.txt");
        assert_eq!(filename(r"folder\file:stream"), "file_stream");
        assert_eq!(filename(" . "), "attachment.bin");
        assert!(filename(&"文".repeat(100)).len() <= 180);
    }
    #[test]
    fn limits_cdn_destinations() {
        assert!(allowed(&Url::parse("https://d0.cldisk.com/a").unwrap()));
        for bad in [
            "https://d0.cldisk.com.example.org/a",
            "http://d0.cldisk.com/a",
            "https://user@d0.cldisk.com/a",
            "https://127.0.0.1/a",
            "https://d0.cldisk.com:8443/a",
        ] {
            assert!(!allowed(&Url::parse(bad).unwrap()));
        }
    }

    #[tokio::test]
    async fn streams_complete_response_and_does_not_overwrite() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let serving = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 7\r\nConnection: close\r\n\r\nfixture").unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let u = Url::parse(&format!("http://{address}/sample")).unwrap();
        // Production passes only URLs that have already passed the CDN allowlist.
        assert!(
            transfer(&http, u.clone(), dir.path(), "test.pdf")
                .await
                .unwrap()
        );
        assert!(!transfer(&http, u, dir.path(), "test.pdf").await.unwrap());
        assert_eq!(
            std::fs::read(dir.path().join("test.pdf")).unwrap(),
            b"fixture"
        );
        serving.join().unwrap();
    }
}
