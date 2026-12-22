use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const BIN: &str = env!("CARGO_BIN_EXE_xxt");

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn mcp_stdio_lists_and_calls_read_only_tools() {
    let mut server = Server(
        Command::new(BIN)
            .args(["mcp", "--demo"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    let mut writer = server.0.stdin.take().unwrap();
    let reader = BufReader::new(server.0.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in reader.lines() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut send = |v: Value| {
        writeln!(writer, "{v}").unwrap();
        writer.flush().unwrap();
    };
    let receive = || -> Value {
        let line = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("no stdio MCP reply")
            .unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("non-JSON MCP stdout: {line}"))
    };
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}
        }}),
    );
    let init = receive();
    assert_eq!(init["id"], 1);
    assert!(
        init["result"]["capabilities"]["tools"].is_object(),
        "{init}"
    );
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let tools = receive();
    let tools = tools["result"]["tools"].as_array().unwrap();
    let names = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();

    assert_eq!(
        names,
        std::collections::BTreeSet::from([
            "login",
            "list_courses",
            "list_homework",
            "get_homework_detail",
            "plan_homework_download",
            "download_homework",
            "list_materials",
            "plan_material_download",
            "download_material"
        ])
    );
    for tool in tools {
        let writes = matches!(
            tool["name"].as_str(),
            Some("login" | "download_homework" | "download_material")
        );
        assert_eq!(tool["annotations"]["readOnlyHint"], !writes);
        assert!(!tool["inputSchema"].to_string().contains("save_dir"));
    }
    for (i, (name, args)) in [
        ("list_courses", json!({})),
        ("get_homework_detail", json!({"course":"数字","index":1})),
        ("plan_homework_download", json!({"course":"数字","index":1})),
        (
            "plan_material_download",
            json!({"course":"数字","data_id":"22"}),
        ),
        ("download_homework", json!({"course":"数字","index":1})),
        ("download_material", json!({"course":"数字","data_id":"22"})),
    ]
    .into_iter()
    .enumerate()
    {
        send(
            json!({"jsonrpc":"2.0","id":i+3,"method":"tools/call","params":{"name":name,"arguments":args}}),
        );
        let res = receive();
        assert!(!res.to_string().contains("private"));
        let out = &res["result"]["structuredContent"];
        match i {
            0 => assert_eq!(out["items"][0]["name"], "数字电路"),
            1 => assert_eq!(out["detail"]["attachments"][0]["name"], "实验指导.docx"),
            2 | 3 => assert_eq!(out["items"][0]["status"], "planned"),
            _ => assert_eq!(res["result"]["isError"], true),
        }
    }
}

fn demo(args: &[&str]) -> Value {
    let out = Command::new(BIN)
        .args(["--demo", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8(out.stdout).unwrap();
    for item in [
        "private",
        "secret",
        "0123456789abcdef",
        "enc=",
        "cpi",
        "cldisk.com",
    ] {
        assert!(!s.contains(item));
    }
    serde_json::from_str(&s).unwrap()
}

#[test]
fn homework_detail_matches_batch_and_hides_submissions() {
    let one = demo(&["hw-info", "20", "1"]);
    assert_eq!(
        one["detail"]["description"],
        "画出 A & B 的真值表。\n提交实验报告。"
    );
    assert_eq!(one["detail"]["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(demo(&["hw-ls", "数字", "--full"])["items"][0], one);
    assert!(demo(&["hw-ls", "数字"])["items"][0].get("detail").is_none());
}
#[test]
fn folder_depth_and_filter() {
    assert_eq!(
        demo(&["materials", "数字", "--depth", "0"])["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let found = demo(&["materials", "数字", "-k", "模板"]);
    assert_eq!(found["items"][0]["folder"], "实验/");
    assert_eq!(found["items"][0]["data_id"], "22");
}
#[test]
fn plans_have_limits_and_no_network() {
    assert_eq!(
        demo(&["download", "数字", "--all", "--dry-run", "--max-files", "1"])["limited"],
        true
    );
    let hw = demo(&["hw-download", "数字", "--all", "--dry-run"]);
    assert_eq!(hw["items"][0]["status"], "planned");
    assert_eq!(hw["items"][1]["status"], "skipped");
}
#[test]
fn demo_rejects_writes_and_implicit_bulk_operations() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["hw-download", "数字", "1"][..],
        &["download", "数字", "--all"],
        &["download", "数字", "--dry-run"],
        &["hw-download", "数字", "--dry-run"],
        &["hw-download", "数字", "1", "--all", "--dry-run"],
        &["hw-info", "数字", "0"],
        &["login"],
    ] {
        assert!(
            !Command::new(BIN)
                .current_dir(tmp.path())
                .arg("--demo")
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
}
#[test]
fn missing_credentials_never_echo_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(BIN)
        .arg("login")
        .env("XXT_HOME", tmp.path())
        .env("CHAOXING_PASSWORD", "private-fixture")
        .env_remove("CHAOXING_PHONE")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("private-fixture"));
}
