use anyhow::{Result, bail};
use url::Url;

pub fn page(url: &Url) -> Result<String> {
    let has = |key: &str, value: &str| url.query_pairs().any(|(k, v)| k == key && v == value);
    let s = match url.path() {
        "/base" => "var fid = '1';",
        "/mooc2-ans/visit/courselistdata" => {
            r#"<div><a href="/visit/stucoursemiddle?courseid=10&amp;clazzid=20&amp;cpi=30"><span class="course-name" title="数字电路">数字电路</span></a><p class="line2 color3" title="李老师"></p></div>"#
        }
        "/visit/stucoursemiddle" => {
            r#"<input id="workEnc" value="demo"><input id="openc" value="open"><input id="enc" value="token">"#
        }
        "/mooc2/work/list" => {
            r#"<li onclick="goTask(this);" data="%2Fmooc-ans%2Fmooc2%2Fwork%2Ftask%3FworkId%3D1%26enc%3Dprivate"><p class="overHidden2 fl">逻辑门实验</p><p class="status fl">未提交</p></li>
        <li onclick="goTask(this);" data="/mooc-ans/mooc2/work/task?workId=2"><p class="overHidden2 fl">课后练习</p><p class="status fl">已完成</p></li>"#
        }
        "/mooc-ans/mooc2/work/task" if has("workId", "1") => {
            r#"<div class="infoHead">题量: 1 满分: 100 作答时间: 09-01 08:00 至 09-08 18:00</div>
        <div class="questionLi"><div class="mark_name"><span class="qtContent"><p>画出 A &amp; B 的真值表。</p><p>提交实验报告。</p><iframe class="attach-iframe" filename="实验指导.docx" objectid="0123456789abcdef"></iframe></span></div>
        <div class="mark_answer"><iframe class="attach-iframe" filename="private.docx" objectid="fedcba9876543210"></iframe></div></div>"#
        }
        "/mooc-ans/mooc2/work/task" => {
            r#"<div class="infoHead">题量: 1</div><div class="questionLi"><div class="mark_name">什么是组合逻辑？</div></div>"#
        }
        "/mooc2-ans/coursedata/stu-datalist" if has("dataId", "21") => {
            r#"<ul isdown="1"><li><dl><dt onclick="toOpen('报告模板.docx','docx',22,'x','','',0,0,'','')"></dt></dl><a href="/coursedata/downloadData?dataId=22">下载</a></li></ul>"#
        }
        "/mooc2-ans/coursedata/stu-datalist" => {
            r#"<ul isdown="1"><li><dl><dt onclick="toOpen('电路讲义.pdf','pdf',11,'x','','',0,0,'','')"></dt></dl><a href="/coursedata/downloadData?dataId=11">下载</a></li></ul>
        <ul><li><dl><dt onclick="toOpen('实验','afolder',21,'x','','',0,0,'','secret')"></dt></dl></li></ul>"#
        }
        _ => bail!("演示数据未覆盖该请求"),
    };
    Ok(s.into())
}
