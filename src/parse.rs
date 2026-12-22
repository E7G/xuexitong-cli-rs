use anyhow::{Context, Result, ensure};
use percent_encoding::percent_decode_str;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde::Serialize;
use std::collections::HashSet;
use url::Url;

pub fn sel(css: &str) -> Selector {
    Selector::parse(css).expect("static selector")
}
pub fn text(el: ElementRef<'_>) -> String {
    el.text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
fn decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}
#[derive(Serialize, Clone)]
pub struct Course {
    pub name: String,
    pub teacher: String,
    pub courseid: String,
    pub clazzid: String,
    #[serde(skip)]
    pub cpi: String,
}
impl Course {
    pub fn params(&self) -> [(&str, &str); 3] {
        [
            ("courseid", &self.courseid),
            ("clazzid", &self.clazzid),
            ("cpi", &self.cpi),
        ]
    }
}
pub fn courses(page: &str) -> Result<Vec<Course>> {
    let doc = Html::parse_document(page);
    let mut rows = vec![];
    let mut seen = HashSet::new();
    let base = Url::parse("https://mooc1.chaoxing.com")?;
    for a in doc.select(&sel("a[href*='stucoursemiddle']")) {
        let Ok(u) = base.join(a.attr("href").unwrap_or("")) else {
            continue;
        };
        let field = |key: &str| {
            u.query_pairs()
                .find(|(k, v)| k == key && !v.is_empty() && v.bytes().all(|x| x.is_ascii_digit()))
                .map(|(_, v)| v.into_owned())
        };
        let (Some(courseid), Some(clazzid), Some(cpi)) =
            (field("courseid"), field("clazzid"), field("cpi"))
        else {
            continue;
        };
        let Some(title) = a.select(&sel(".course-name")).next() else {
            continue;
        };
        if !seen.insert((courseid.clone(), clazzid.clone(), cpi.clone())) {
            continue;
        }
        let name = title
            .attr("title")
            .map(str::to_string)
            .unwrap_or_else(|| text(title));
        let teacher = a
            .parent()
            .and_then(ElementRef::wrap)
            .and_then(|e| e.select(&sel("p.line2.color3")).next())
            .or_else(|| a.select(&sel("p.overHidden2")).next())
            .map(|e| {
                e.attr("title")
                    .map(str::to_string)
                    .unwrap_or_else(|| text(e))
            })
            .unwrap_or_default();
        rows.push(Course {
            name,
            teacher,
            courseid,
            clazzid,
            cpi,
        });
    }
    ensure!(
        !rows.is_empty() || page.contains("暂无课程") || page.contains("还没有课程"),
        "未识别到课程列表，请检查账号或网页版本"
    );
    Ok(rows)
}

pub fn work_keys(page: &str) -> Result<[String; 3]> {
    let doc = Html::parse_document(page);
    let value = |id: &str| {
        doc.select(&sel(id))
            .next()
            .and_then(|e| e.attr("value"))
            .unwrap_or("")
            .to_owned()
    };
    let keys = [value("#workEnc"), value("#openc"), value("#enc")];
    ensure!(!keys[0].is_empty(), "未开放作业或课程页缺少作业入口");
    Ok(keys)
}
#[derive(Serialize, Clone)]
pub struct Task {
    pub index: usize,
    pub title: String,
    pub status: String,
    #[serde(skip)]
    pub link: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Detail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
pub fn tasks(page: &str) -> Result<Vec<Task>> {
    let doc = Html::parse_document(page);
    let mut items = vec![];
    for el in doc.select(&sel("li[data][onclick*='goTask']")) {
        let title = el
            .select(&sel("p.overHidden2, .work-name"))
            .next()
            .map(text)
            .context("作业缺少标题")?;
        let status = el
            .select(&sel("p.status"))
            .next()
            .map(text)
            .unwrap_or_default();
        let raw = el.attr("data").unwrap_or("");
        let link = if raw.starts_with("https://") || raw.starts_with('/') {
            raw.to_owned()
        } else {
            decode(raw)
        };
        items.push(Task {
            index: items.len() + 1,
            title,
            status,
            link,
            detail: None,
            error: None,
        });
    }
    ensure!(
        !items.is_empty()
            || [
                "暂无作业",
                "还没有作业",
                "没有相关作业",
                "暂无相关作业",
                "0/0",
                "暂无数据"
            ]
            .iter()
            .any(|s| page.contains(s)),
        "未识别到作业列表"
    );
    Ok(items)
}

#[derive(Clone, Serialize)]
pub struct Material {
    pub name: String,
    pub kind: String,
    pub data_id: String,
    pub folder: String,
    pub downloadable: bool,
    #[serde(skip)]
    pub enc: String,
}
pub fn materials(page: &str, folder: &str) -> Result<Vec<Material>> {
    let doc = Html::parse_document(page);
    let pattern = Regex::new(
        r#"toOpen\(\s*'([^']*)'\s*,\s*'([^']*)'\s*,\s*'?(\d+)'?\s*,(?:[^,]*,){6}\s*'([^']*)'"#,
    )?;
    let mut files = vec![];
    for el in doc.select(&sel("dt[onclick*='toOpen']")) {
        let m = pattern
            .captures(el.attr("onclick").unwrap_or(""))
            .context("无法识别资料条目")?;
        let kind = m[2].to_string();
        let name = decode(&m[1]);
        let container = el.ancestors().filter_map(ElementRef::wrap).find(|e| {
            e.attr("isdown").is_some() || e.value().classes().any(|c| c == "dataBody_td")
        });
        let downloadable = container.is_some_and(|row| {
            row.attr("isdown") != Some("0")
                && row
                    .select(&sel("a[href*='/coursedata/downloadData?']"))
                    .any(|a| {
                        let Some(link) = a.attr("href").and_then(|s| {
                            Url::parse("https://mooc1.chaoxing.com").ok()?.join(s).ok()
                        }) else {
                            return false;
                        };
                        link.query_pairs().any(|(k, v)| k == "dataId" && v == m[3])
                    })
        }) && kind != "afolder";
        files.push(Material {
            name,
            kind,
            data_id: m[3].to_string(),
            folder: folder.into(),
            downloadable,
            enc: m[4].to_string(),
        });
    }
    ensure!(
        !files.is_empty()
            || ["暂无资料", "还没有资料", "暂无数据", "暂无文件", "空空如也"]
                .iter()
                .any(|s| page.contains(s)),
        "未识别到资料列表"
    );
    Ok(files)
}

#[derive(Clone, Serialize)]
pub struct Attachment {
    pub name: String,
    #[serde(skip)]
    pub object_id: Option<String>,
}
#[derive(Clone, Serialize)]
pub struct Detail {
    pub info: String,
    pub description: String,
    pub attachments: Vec<Attachment>,
}
fn prompt_text(root: ElementRef<'_>) -> String {
    use ego_tree::iter::Edge;
    use scraper::Node;
    let mut out = String::new();
    let mut hidden = 0;
    for edge in root.traverse() {
        let (node, open) = match edge {
            Edge::Open(n) => (n, true),
            Edge::Close(n) => (n, false),
        };
        match node.value() {
            Node::Text(t) if open && hidden == 0 => out.push_str(t),
            Node::Element(el) => {
                if matches!(
                    el.name(),
                    "script" | "style" | "iframe" | "template" | "noscript"
                ) || el.attr("hidden").is_some()
                    || el.classes().any(|c| {
                        matches!(
                            c,
                            "mark_answer"
                                | "stuAnswerContent"
                                | "rightAnswerContent"
                                | "mark_score"
                                | "colorShallow"
                        )
                    })
                {
                    hidden += if open { 1 } else { -1 };
                    continue;
                }
                if hidden != 0 {
                    continue;
                }
                match el.name() {
                    "br" | "p" | "div" | "tr" | "li" | "pre" | "h2" | "h3" => out.push('\n'),
                    "td" | "th" if !open => out.push('\t'),
                    "img" if open => out.push_str(
                        el.attr("alt")
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("【图片见网页】"),
                    ),
                    _ => (),
                }
            }
            _ => (),
        }
    }
    out.replace('\u{a0}', " ")
        .lines()
        .map(str::trim_end)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn in_answer(el: ElementRef<'_>) -> bool {
    el.ancestors().filter_map(ElementRef::wrap).any(|e| {
        e.value().classes().any(|c| {
            matches!(
                c,
                "mark_answer" | "stuAnswerContent" | "rightAnswerContent" | "mark_answer_key"
            )
        })
    })
}

pub fn detail(page: &str) -> Result<Detail> {
    let doc = Html::parse_document(page);
    let info = doc
        .select(&sel(".infoHead"))
        .next()
        .map(text)
        .unwrap_or_default();
    let disabled = doc
        .select(&sel("#allowDownloadAttachment"))
        .any(|n| n.attr("value") != Some("1"))
        || page.contains("window.ATTACH__NO_DOWNLOAD_PATH")
            && doc
                .select(&sel("#allowDownloadAttachment"))
                .next()
                .is_none()
        || Regex::new(r#"forbidDownload\s*=\s*['"]?(1|true)"#)?.is_match(page);
    let mut questions = vec![];
    let mut attachments = vec![];
    let mut ids = HashSet::new();
    // Work only inside question stems: submitted files use the very same iframe class.
    for stem in doc.select(&sel(
        ".questionLi .mark_name, .questionLi .questionStem, .work-description",
    )) {
        if stem.ancestors().filter_map(ElementRef::wrap).any(|e| {
            e.value().classes().any(|c| {
                matches!(
                    c,
                    "mark_answer" | "stuAnswerContent" | "rightAnswerContent" | "mark_name"
                )
            })
        }) {
            continue;
        }
        let body = stem.select(&sel(".qtContent")).next().unwrap_or(stem);
        let mut question = prompt_text(body);
        if let Some(parent) = stem
            .ancestors()
            .filter_map(ElementRef::wrap)
            .find(|e| e.value().classes().any(|c| c == "questionLi"))
        {
            for opt in parent.select(&sel(".mark_letter li, .mark_option li, .answerList li")) {
                if in_answer(opt) {
                    continue;
                }
                question.push('\n');
                question.push_str(&prompt_text(opt));
            }
        }
        if !question.is_empty() {
            questions.push(question);
        }
        for file in stem.select(&sel(
            "iframe.attach-iframe[objectid], .attachNew span[data]",
        )) {
            if in_answer(file) {
                continue;
            }
            let id = file
                .attr("objectid")
                .or_else(|| file.attr("data"))
                .unwrap_or("");
            if !ids.insert(id.to_string()) {
                continue;
            }
            let name = file
                .attr("filename")
                .map(decode)
                .unwrap_or_else(|| text(file));
            let name = if name.trim().is_empty() {
                "attachment.bin".to_string()
            } else {
                name
            };
            let valid =
                (16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
            attachments.push(Attachment {
                name,
                object_id: (!disabled && valid).then(|| id.to_owned()),
            });
        }
    }
    ensure!(
        !info.is_empty() || !questions.is_empty() || !attachments.is_empty(),
        "未识别到作业详情；可能未开放题干或需要网页验证"
    );
    Ok(Detail {
        info,
        description: questions.join("\n\n"),
        attachments,
    })
}
pub fn download_link(page: &str) -> Option<Url> {
    let doc = Html::parse_document(page);
    let a = doc.select(&sel("a.btnDown[href]")).next()?;
    if a.attr("disabled").is_some()
        || a.attr("hidden").is_some()
        || a.value().classes().any(|s| s == "disabled")
        || a.attr("style")
            .unwrap_or("")
            .replace(' ', "")
            .contains("display:none")
    {
        return None;
    }
    Url::parse(a.attr("href")?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks_download_when_explicitly_disabled() {
        let d=detail(r#"<input id="allowDownloadAttachment" value="0"><div class="questionLi"><div class="mark_name">说明<iframe class="attach-iframe" objectid="abcdef0123456789" filename="guide.zip"></iframe></div></div>"#).unwrap();
        assert_eq!(d.attachments[0].name, "guide.zip");
        assert!(d.attachments[0].object_id.is_none());
    }
    #[test]
    fn drops_answer_markup_and_preserves_table_text() {
        let d=detail(r#"<div class="questionLi"><div class="mark_name"><script>hidden</script><p>1 &lt; 2</p><table><tr><td>A</td><td>B</td></tr></table></div><div class="mark_answer">submitted</div></div>"#).unwrap();
        assert_eq!(d.description, "1 < 2\nA\tB");
    }
    #[test]
    fn recognizes_missing_or_hidden_download_buttons() {
        assert!(download_link("<a href='https://d0.cldisk.com/x'>预览</a>").is_none());
        assert!(
            download_link("<a class='btnDown' hidden href='https://d0.cldisk.com/x'></a>")
                .is_none()
        );
        assert!(download_link("<a class='btnDown' href='https://d0.cldisk.com/x'></a>").is_some());
    }
    #[test]
    fn unrecognized_pages_are_not_empty_successes() {
        assert!(detail("用户登录").is_err());
        assert!(tasks("unknown").is_err());
        assert!(courses("unknown").is_err());
        assert!(materials("unknown", "").is_err());
        assert!(work_keys("<input id='enc' value='x'>").is_err());
        assert!(tasks("暂无作业").unwrap().is_empty());
    }
    #[test]
    fn denied_material_is_never_planned() {
        let s = r#"<ul isdown="0"><li><dl><dt onclick="toOpen('notes.pdf','pdf',1,'x','','',0,0,'','')"></dt></dl><a href="/coursedata/downloadData?dataId=1">下载</a></li></ul>"#;
        assert!(!materials(s, "").unwrap()[0].downloadable);
    }
    #[test]
    fn accepts_both_school_id_formats() {
        assert_eq!(crate::auth::fid(r#"{"fid":"22"}"#).unwrap(), "22");
        assert_eq!(crate::auth::fid("var fid = '12'").unwrap(), "12");
        assert!(crate::auth::fid("unknown school").is_err());
    }
}
