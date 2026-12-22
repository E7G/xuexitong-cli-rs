use aes::Aes128;
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cbc::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use cookie_store::{CookieStore, serde::json as cookies};
use reqwest::{Client, redirect::Policy};
use reqwest_cookie_store::CookieStoreMutex;
use serde_json::Value;
use std::{
    env, fs,
    io::{BufReader, IsTerminal},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

pub const BASE: &str = "https://i.chaoxing.com/base";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
pub fn home() -> Result<PathBuf> {
    if let Some(p) = env::var_os("XXT_HOME").filter(|s| !s.is_empty()) {
        return Ok(p.into());
    }
    let root = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|s| PathBuf::from(s).join(".config")))
    };
    Ok(root.context("请设置 XXT_HOME")?.join("xuexitong-cli-rs"))
}

pub fn trusted(u: &Url) -> bool {
    u.scheme() == "https"
        && u.port_or_known_default() == Some(443)
        && u.username().is_empty()
        && u.password().is_none()
        && u.domain()
            .is_some_and(|h| h.ends_with(".chaoxing.com") || h == "chaoxing.com")
}

fn http(jar: Arc<CookieStoreMutex>) -> Result<Client> {
    Client::builder()
        .cookie_provider(jar)
        .https_only(true)
        .user_agent(UA)
        .referer(false)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(24))
        .build()
        .context("初始化学习通客户端失败")
}
pub fn session() -> Result<Client> {
    let f =
        fs::File::open(home()?.join("session.json")).context("找不到会话，请先运行 xxt login")?;
    let jar = cookies::load(BufReader::new(f)).map_err(|_| anyhow!("会话文件无效，请重新登录"))?;
    http(Arc::new(CookieStoreMutex::new(jar)))
}

fn credentials(interactive: bool) -> Result<(Zeroizing<String>, Zeroizing<String>)> {
    match (
        env::var("CHAOXING_PHONE").ok(),
        env::var("CHAOXING_PASSWORD").ok(),
    ) {
        (Some(u), Some(p)) => return Ok((Zeroizing::new(u), Zeroizing::new(p))),
        (None, None) => (),
        _ => bail!("CHAOXING_PHONE 和 CHAOXING_PASSWORD 需一起设置"),
    }
    let path = home()?.join("config.json");
    if path.exists() {
        let raw = Zeroizing::new(fs::read_to_string(path).context("无法读取配置")?);
        let mut cfg: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .map_err(|_| anyhow!("配置不是有效 JSON"))?;
        if let (Value::String(u), Value::String(p)) = (cfg["phone"].take(), cfg["password"].take())
        {
            return Ok((Zeroizing::new(u), Zeroizing::new(p)));
        }
        bail!("配置需要 phone 和 password 字符串")
    }
    ensure!(
        interactive && std::io::stdin().is_terminal(),
        "请先在本机终端运行 xxt login 或配置学习通环境变量"
    );
    Ok((
        Zeroizing::new(rpassword::prompt_password("学习通账号（不回显）：")?),
        Zeroizing::new(rpassword::prompt_password("学习通密码（不回显）：")?),
    ))
}

// Compatible with the public web form; the transport is always HTTPS.
fn encode(s: &str) -> Result<String> {
    let key = b"u2oh6Vu^HWe4_AES";
    let mut out = vec![0; s.len() + 16];
    let data = cbc::Encryptor::<Aes128>::new(key.into(), key.into())
        .encrypt_padded_b2b_mut::<Pkcs7>(s.as_bytes(), &mut out)
        .map_err(|_| anyhow!("登录参数编码失败"))?;
    Ok(STANDARD.encode(data))
}
pub async fn login(interactive: bool) -> Result<()> {
    let (name, pass) = credentials(interactive)?;
    ensure!(
        !name.trim().is_empty() && !pass.is_empty(),
        "账号或密码为空"
    );
    let jar = Arc::new(CookieStoreMutex::new(CookieStore::default()));
    let client = http(jar.clone())?;
    let data: Value = client
        .post("https://passport2.chaoxing.com/fanyalogin")
        .form(&[
            ("fid", "-1"),
            ("uname", &encode(name.trim())?),
            ("password", &encode(&pass)?),
            ("refer", "https%3A%2F%2Fi.chaoxing.com"),
            ("t", "true"),
            ("forbidotherlogin", "0"),
            ("validate", ""),
            ("doubleFactorLogin", "0"),
            ("independentId", "0"),
        ])
        .send()
        .await
        .map_err(|_| anyhow!("连接学习通登录服务失败"))?
        .json()
        .await
        .map_err(|_| anyhow!("登录响应不是 JSON，请先在网页确认登录状态"))?;
    ensure!(
        data["status"] == true,
        "登录失败，请检查账号或先在学习通网页完成验证"
    );

    fid(&html(&client, Url::parse(BASE)?).await?)?;
    let dir = home()?;
    fs::create_dir_all(&dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    let store = jar.lock().map_err(|_| anyhow!("读取会话失败"))?;
    cookies::save_incl_expired_and_nonpersistent(&store, tmp.as_file_mut())
        .map_err(|_| anyhow!("保存会话失败"))?;
    tmp.persist(dir.join("session.json"))
        .map_err(|_| anyhow!("无法保存会话文件"))?;
    Ok(())
}
pub fn fid(page: &str) -> Result<String> {
    regex::Regex::new(r#"(?:"fid"\s*:|\b(?:var\s+)?fid\s*=)\s*["']?([0-9]+)"#)?
        .captures(page)
        .map(|m| m[1].to_string())
        .context("学习通会话过期或无法识别学校，请重新运行 xxt login")
}
pub fn redirect(from: &Url, r: &reqwest::Response) -> Result<Url> {
    let dest = r
        .headers()
        .get("location")
        .and_then(|x| x.to_str().ok())
        .context("跳转缺少地址")?;
    let mut u = from.join(dest).context("跳转格式错误")?;
    if u.scheme() == "http" && u.port().is_none() {
        let _ = u.set_scheme("https");
    }
    Ok(u)
}
pub async fn html(client: &Client, url: Url) -> Result<String> {
    ensure!(trusted(&url), "非学习通页面");
    let mut url = url;
    let mut redirects = 0;
    let res = loop {
        let r = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| anyhow!("连接学习通失败，请检查网络"))?;
        if !r.status().is_redirection() {
            break r;
        }
        redirects += 1;
        ensure!(redirects <= 6, "网页重定向过多");
        url = redirect(&url, &r)?;

        ensure!(trusted(&url), "网页跳转到未支持的站点");
    };
    read_html(res).await
}
pub async fn read_html(mut res: reqwest::Response) -> Result<String> {
    ensure!(
        res.status().is_success(),
        "学习通返回 HTTP {}",
        res.status().as_u16()
    );
    ensure!(
        res.url().domain() != Some("passport2.chaoxing.com"),
        "请重新运行 xxt login"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| anyhow!("网页传输中断"))? {
        ensure!(bytes.len() + chunk.len() <= 12 * 1024 * 1024, "页面过大");
        bytes.extend_from_slice(&chunk);
    }
    let page = String::from_utf8_lossy(&bytes);
    ensure!(
        !page.contains("用户登录")
            && !page.contains("没有此页面访问权限")
            && !page.contains("antispiderShowVerify"),
        "登录失效、访问受限或需要网页验证"
    );
    Ok(page.into_owned())
}
