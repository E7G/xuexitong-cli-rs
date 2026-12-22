use crate::{
    auth,
    parse::{self, Course, Material, Task},
};
use anyhow::{Result, ensure};
use reqwest::Client;
use url::Url;

pub const COURSE: &str = "https://mooc2-ans.chaoxing.com/mooc2-ans/visit/courselistdata";
pub const MIDDLE: &str = "https://mooc1.chaoxing.com/visit/stucoursemiddle";
pub const WORK: &str = "https://mooc1.chaoxing.com/mooc2/work/list";
pub const MATERIAL: &str = "https://mooc2-ans.chaoxing.com/mooc2-ans/coursedata/stu-datalist";

pub struct Api {
    pub client: Client,
    pub demo: bool,
}
impl Api {
    pub fn new(demo: bool) -> Result<Self> {
        Ok(Self {
            demo,
            client: if demo {
                Client::builder().build()?
            } else {
                auth::session()?
            },
        })
    }
    pub async fn get(&self, url: Url) -> Result<String> {
        if self.demo {
            return crate::demo::page(&url);
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        auth::html(&self.client, url).await
    }
    pub async fn courses(&self) -> Result<Vec<Course>> {
        let fid = auth::fid(&self.get(Url::parse(auth::BASE)?).await?)?;
        let u = Url::parse_with_params(
            COURSE,
            [
                ("courseType", "1"),
                ("courseFid", &fid),
                ("courseTeacherid", "0"),
                ("courseOrderBy", "0"),
            ],
        )?;
        parse::courses(&self.get(u).await?)
    }
    pub async fn tasks(&self, c: &Course) -> Result<Vec<Task>> {
        let mut u = Url::parse_with_params(MIDDLE, c.params())?;
        u.query_pairs_mut()
            .extend_pairs([("ismooc2", "1"), ("v", "2")]);
        let [work, openc, enc] = parse::work_keys(&self.get(u).await?)?;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis()
            .to_string();
        let u = Url::parse_with_params(
            WORK,
            [
                ("courseId", c.courseid.as_str()),
                ("classId", &c.clazzid),
                ("cpi", &c.cpi),
                ("ut", "s"),
                ("openc", &openc),
                ("enc", &work),
                ("t", &ts),
                ("stuenc", &enc),
                ("isdisplaytable", "2"),
            ],
        )?;
        parse::tasks(&self.get(u).await?)
    }
    pub async fn folder(
        &self,
        c: &Course,
        id: &str,
        enc: &str,
        folder: &str,
    ) -> Result<Vec<Material>> {
        let mut u = Url::parse_with_params(MATERIAL, c.params())?;
        u.query_pairs_mut().append_pair("ut", "s");
        if !id.is_empty() {
            u.query_pairs_mut()
                .extend_pairs([("dataId", id), ("enc", enc)]);
        }
        parse::materials(&self.get(u).await?, folder)
    }
    pub async fn course(&self, selector: &str) -> Result<Course> {
        choose(self.courses().await?, selector)
    }
    pub async fn homework(
        &self,
        c: &Course,
        index: Option<usize>,
        full: bool,
    ) -> Result<Vec<Task>> {
        let mut tasks = self.tasks(c).await?;
        if let Some(n) = index {
            tasks.retain(|t| t.index == n);
            ensure!(!tasks.is_empty(), "请输入 hw-ls 中的作业序号（从 1 开始）");
        }
        if full || index.is_some() {
            for t in &mut tasks {
                let result = async { parse::detail(&self.get(Self::task_url(t)?).await?) }.await;
                match result {
                    Ok(d) => t.detail = Some(d),
                    Err(e) if index.is_some() => return Err(e),
                    Err(e) => t.error = Some(e.to_string()),
                }
            }
        }
        Ok(tasks)
    }
    pub async fn materials(
        &self,
        c: &Course,
        depth: u8,
        keyword: Option<&str>,
    ) -> Result<Vec<Material>> {
        use std::collections::{HashSet, VecDeque};
        ensure!(depth <= 8, "目录深度应为 0–8");
        let mut queue = VecDeque::from([(String::new(), String::new(), String::new(), 0)]);
        let mut seen = HashSet::new();
        let keyword = keyword.unwrap_or("").to_lowercase();
        let mut items = vec![];
        let mut visited = 0;
        while let Some((id, enc, path, level)) = queue.pop_front() {
            visited += 1;
            ensure!(visited <= 80, "超过 80 个目录，请缩小查询深度");
            for file in self.folder(c, &id, &enc, &path).await? {
                if !seen.insert(file.data_id.clone()) {
                    continue;
                }
                if file.kind == "afolder" && level < depth {
                    queue.push_back((
                        file.data_id.clone(),
                        file.enc.clone(),
                        format!("{path}{}/", file.name),
                        level + 1,
                    ));
                }
                if file.name.to_lowercase().contains(&keyword) {
                    items.push(file)
                }
            }
        }
        Ok(items)
    }
    pub fn task_url(t: &Task) -> Result<Url> {
        let u = Url::parse(WORK)?.join(&t.link)?;
        ensure!(
            auth::trusted(&u)
                && matches!(
                    u.domain(),
                    Some("mooc1.chaoxing.com" | "mooc2-ans.chaoxing.com")
                )
                && matches!(u.path(), "/mooc-ans/mooc2/work/task" | "/mooc2/work/task"),
            "未识别到作业详情入口"
        );
        Ok(u)
    }
}

fn choose(mut list: Vec<Course>, key: &str) -> Result<Course> {
    let key = key.trim().to_lowercase();
    ensure!(!key.is_empty(), "请输入课程名或班级 ID");
    let exact = |c: &Course| c.clazzid == key || c.courseid == key || c.name.to_lowercase() == key;
    if list.iter().any(exact) {
        list.retain(exact)
    } else {
        list.retain(|c| c.name.to_lowercase().contains(&key))
    }
    ensure!(!list.is_empty(), "找不到课程，请运行 xxt courses");
    ensure!(list.len() == 1, "匹配多门课程，请改用 courses 中的班级 ID");
    Ok(list.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_courses_need_an_id() {
        let mut cs=parse::courses(r#"<a href="/visit/stucoursemiddle?courseid=1&amp;clazzid=2&amp;cpi=3"><span class="course-name">电路</span></a>"#).unwrap();
        let mut other = cs[0].clone();
        other.clazzid = "4".into();
        cs.push(other);
        assert!(choose(cs.clone(), "电路").is_err());
        assert_eq!(choose(cs, "4").unwrap().clazzid, "4");
    }
    #[test]
    fn only_accepts_task_detail_urls() {
        let mut t = Task {
            index: 1,
            title: String::new(),
            status: String::new(),
            link: String::new(),
            error: None,
            detail: None,
        };
        for link in [
            "https://example.org/mooc2/work/task",
            "/mooc2/work/submit",
            "http://mooc1.chaoxing.com/mooc2/work/task",
            "/mooc2/exam",
        ] {
            t.link = link.to_string();
            assert!(Api::task_url(&t).is_err());
        }
    }
}
