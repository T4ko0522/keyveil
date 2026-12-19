use keyveil_core::Audit;
use keyveil_history::{History, Record};
use serde_json::{Value, json};
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
fn row(id: &str, timestamp: u64, kind: &str, harness: &str, event: Value) -> Record {
    let field = |value| json!({"value":value,"source":"Detected","claim":null});
    serde_json::from_value(
        json!({"id":id,"timestamp":timestamp,"type":kind,"executable":"/test",
        "identity":{"harness":field(harness),"provider":field("test"),"model":field("test")},
        "use_auth_cache":false,"event":event}),
    )
    .unwrap()
}
fn finish(result: &str, elapsed: u64) -> Value {
    json!({"stage":"finished","result":result,"elapsed_ms":elapsed,"exit_code":null,"reason":null})
}
fn run(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_keyveil"))
        .env_clear()
        .env("HOME", root)
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn history_stats_applies_all_existing_filters_and_counts_one_request_once() {
    let root = tempfile::tempdir().unwrap();
    let store = History::new(root.path().join(".local/state/keyveil"), Audit::default());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for record in [
        row(
            "a",
            now - 2,
            "agent-sudo",
            "codex",
            json!({"stage":"received"}),
        ),
        row("a", now - 1, "agent-sudo", "codex", finish("success", 30)),
        row("a", now, "agent-sudo", "codex", finish("success", 30)),
        row("b", now, "agent-sudo", "claude", finish("success", 100)),
        row("c", now, "interaction", "codex", finish("success", 200)),
        row(
            "d",
            now - 7200,
            "agent-sudo",
            "codex",
            finish("success", 300),
        ),
        row("e", now, "agent-sudo", "codex", finish("unknown", 400)),
    ] {
        store.record(record).unwrap();
    }
    let result = run(
        root.path(),
        &[
            "history",
            "--stats",
            "--json",
            "--type",
            "agent-sudo",
            "--harness",
            "codex",
            "--since",
            "1h",
            "--result",
            "success",
        ],
    );
    assert!(result.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        json!([{"type":"agent-sudo","result":"success","count":1,"total_elapsed_ms":30,"mean_elapsed_ms":30.0}])
    );
    let text = run(root.path(), &["history", "--stats", "--result", "unknown"]);
    assert!(text.status.success());
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("unknown") && text.contains("400"));
    assert!(!text.contains("/test"));
    assert!(
        !run(root.path(), &["history", "--stats", "--stats"])
            .status
            .success()
    );
}
#[test]
fn history_stats_empty_and_received_only_have_explicit_json_results() {
    let root = tempfile::tempdir().unwrap();
    let empty = run(root.path(), &["history", "--stats", "--json"]);
    assert!(empty.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&empty.stdout).unwrap(),
        json!([])
    );
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let store = History::new(root.path().join(".local/state/keyveil"), Audit::default());
    store
        .record(row(
            "a",
            now,
            "agent-sudo",
            "codex",
            json!({"stage":"received"}),
        ))
        .unwrap();
    let received = run(root.path(), &["history", "--json", "--stats"]);
    assert!(received.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&received.stdout).unwrap(),
        json!([{"type":"agent-sudo","result":"received","count":1,"total_elapsed_ms":0,"mean_elapsed_ms":null}])
    );
}
