//! Spec 03 AT2: stdio `initialize` → `tools/list` → `tools/call` round-trip
//! against the real `scholara-mcp` binary. Newline-delimited JSON-RPC.

use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Proc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Proc {
    async fn spawn() -> Self {
        let db = std::env::temp_dir().join(format!("scholara-mcp-stdio-{}.sqlite", ulid_id()));
        let mut child = Command::new(env!("CARGO_BIN_EXE_scholara-mcp"))
            .arg("--db")
            .arg(&db)
            // No daemon is running for this test, so the server is the sole
            // writer of its own database (AGENTS.md §3.2).
            .arg("--standalone")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn scholara-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        }
    }

    async fn send(&mut self, v: serde_json::Value) {
        let mut s = serde_json::to_string(&v).unwrap();
        s.push('\n');
        self.stdin.write_all(s.as_bytes()).await.unwrap();
    }

    async fn recv(&mut self) -> serde_json::Value {
        let mut line = String::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            self.stdout.read_line(&mut line),
        )
        .await
        .expect("response timeout")
        .expect("read line");
        serde_json::from_str(line.trim()).expect("valid json response")
    }

    async fn request(
        &mut self,
        id: i64,
        method: &str,
        params: serde_json::Value,
    ) -> serde_json::Value {
        self.send(
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )
        .await;
        self.recv().await
    }
}

fn ulid_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{ms:013}-000000-mcptest")
}

#[tokio::test]
async fn stdio_initialize_list_call() {
    let mut p = Proc::spawn().await;

    let init = p
        .request(
            1,
            "initialize",
            serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "gate", "version": "0.0.0"},
            }),
        )
        .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "scholara-mcp");

    p.send(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;

    let list = p.request(2, "tools/list", serde_json::json!({})).await;
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 12);
    assert!(tools.iter().any(|t| t["name"] == "search_library"));
    assert!(tools.iter().any(|t| t["name"] == "search_full_text"));
    assert!(tools.iter().any(|t| t["name"] == "format_citation"));
    assert!(tools.iter().any(|t| t["name"] == "citation_graph"));
    assert!(tools.iter().any(|t| t["name"] == "get_paper"));

    let empty = p
        .request(
            3,
            "tools/call",
            serde_json::json!({"name": "search_library", "arguments": {}}),
        )
        .await;
    let text = empty["result"]["content"][0]["text"].as_str().unwrap();
    let v: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 0);

    let added = p
        .request(
            4,
            "tools/call",
            serde_json::json!({"name": "add_paper", "arguments": {
                "title": "Socket Paper",
                "item_type": "journal_article",
                "creators": [{"given_name": "Jane", "family_name": "Doe"}],
                "date": "2024-03-15", "year": 2024,
                "doi": "10.1000/socket", "url": "https://example.org/socket",
                "container_title": "Journal of Sockets", "volume": "3",
                "issue": "1", "pages": "1-9", "publisher": "Example Press",
                "abstract_text": "A paper about sockets.", "tags": ["sockets"],
            }}),
        )
        .await;
    let added_text = added["result"]["content"][0]["text"].as_str().unwrap();
    let added_v: serde_json::Value = serde_json::from_str(added_text).unwrap();
    assert!(
        added_v["deep_link"]
            .as_str()
            .unwrap()
            .starts_with("scholara://item/")
    );

    let found = p
        .request(
            5,
            "tools/call",
            serde_json::json!({"name": "search_library", "arguments": {"query": "socket"}}),
        )
        .await;
    let found_text = found["result"]["content"][0]["text"].as_str().unwrap();
    let found_v: serde_json::Value = serde_json::from_str(found_text).unwrap();
    assert_eq!(found_v["items"].as_array().unwrap().len(), 1);

    let added_id = added_v["id"].as_str().unwrap();
    let exported = p
        .request(
            6,
            "tools/call",
            serde_json::json!({"name": "export_bibliography", "arguments": {"ids": [added_id]}}),
        )
        .await;
    let exported_text = exported["result"]["content"][0]["text"].as_str().unwrap();
    let exported_v: serde_json::Value = serde_json::from_str(exported_text).unwrap();
    assert!(
        exported_v["biblatex"].as_str().unwrap().contains("Socket"),
        "got: {exported_text}"
    );

    // The same paper, added twice: the comparison has to call it the same
    // paper, not two different ones.
    let twin = p
        .request(
            7,
            "tools/call",
            serde_json::json!({"name": "add_paper", "arguments": {"title": "Socket Paper", "doi": "10.1000/socket"}}),
        )
        .await;
    let twin_text = twin["result"]["content"][0]["text"].as_str().unwrap();
    let twin_v: serde_json::Value = serde_json::from_str(twin_text).unwrap();
    let twin_id = twin_v["id"].as_str().unwrap();

    let compared = p
        .request(
            8,
            "tools/call",
            serde_json::json!({
                "name": "compare_papers",
                "arguments": {"first": added_id, "second": twin_id},
            }),
        )
        .await;
    let compared_text = compared["result"]["content"][0]["text"].as_str().unwrap();
    let compared_v: serde_json::Value = serde_json::from_str(compared_text).unwrap();
    assert_eq!(compared_v["verdict"], "same_paper", "got: {compared_text}");
    assert_eq!(compared_v["comparison"]["same_doi"], true);
    assert_eq!(compared_v["comparison"]["same_title"], true);

    // The chunk tool is live: a paper with no stored chunks answers an
    // empty list (an unknown id would be an error instead).
    let chunks = p
        .request(
            9,
            "tools/call",
            serde_json::json!({"name": "get_paper_chunks", "arguments": {"id": added_id}}),
        )
        .await;
    let chunks_text = chunks["result"]["content"][0]["text"].as_str().unwrap();
    let chunks_v: serde_json::Value = serde_json::from_str(chunks_text).unwrap();
    assert_eq!(chunks_v["chunks"].as_array().unwrap().len(), 0);

    let missing = p
        .request(
            10,
            "tools/call",
            serde_json::json!({"name": "get_paper_chunks", "arguments": {"id": "no-such-item"}}),
        )
        .await;
    assert!(
        !missing["error"].is_null(),
        "unknown item must error, got: {missing}"
    );

    // Annotations save through the same backend and come back confirmed.
    let ann = p
        .request(
            11,
            "tools/call",
            serde_json::json!({
                "name": "create_annotation",
                "arguments": {
                    "item_id": added_id,
                    "text": "an important span",
                    "note": "check this claim",
                    "page": 2,
                },
            }),
        )
        .await;
    let ann_text = ann["result"]["content"][0]["text"].as_str().unwrap();
    let ann_v: serde_json::Value = serde_json::from_str(ann_text).unwrap();
    assert_eq!(ann_v["saved"], true, "got: {ann_text}");
    assert!(!ann_v["id"].as_str().unwrap().is_empty());

    // Citations format in a named style, plain and HTML.
    let cited = p
        .request(
            12,
            "tools/call",
            serde_json::json!({
                "name": "format_citation",
                "arguments": {"id": added_id, "style": "ieee", "html": true},
            }),
        )
        .await;
    let cited_text = cited["result"]["content"][0]["text"].as_str().unwrap();
    let cited_v: serde_json::Value = serde_json::from_str(cited_text).unwrap();
    assert_eq!(cited_v["style"], "ieee", "got: {cited_text}");
    assert_eq!(cited_v["citation"], "[1]", "got: {cited_text}");
    assert!(
        cited_v["bibliography_entry"]
            .as_str()
            .unwrap()
            .contains("Socket Paper"),
        "got: {cited_text}"
    );
    assert!(cited_v["bibliography_entry_html"].is_string());

    // The graph is real: the twin is a duplicate-group neighbour, and
    // the alias answers the same as the canonical name.
    let graph = p
        .request(
            13,
            "tools/call",
            serde_json::json!({
                "name": "citation_graph",
                "arguments": {"id": added_id, "depth": 1},
            }),
        )
        .await;
    let graph_text = graph["result"]["content"][0]["text"].as_str().unwrap();
    let graph_v: serde_json::Value = serde_json::from_str(graph_text).unwrap();
    assert_eq!(
        graph_v["nodes"].as_array().unwrap().len(),
        2,
        "got: {graph_text}"
    );
    let edges = graph_v["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1, "got: {graph_text}");
    assert_eq!(edges[0]["kind"], "duplicate");
    assert_eq!(edges[0]["matched_on"], "doi");

    // get_paper carries the rich metadata back plus related,
    // attachments and the annotation saved above.
    let paper = p
        .request(
            14,
            "tools/call",
            serde_json::json!({"name": "get_paper", "arguments": {"id": added_id}}),
        )
        .await;
    let paper_text = paper["result"]["content"][0]["text"].as_str().unwrap();
    let paper_v: serde_json::Value = serde_json::from_str(paper_text).unwrap();
    assert_eq!(paper_v["item"]["container_title"], "Journal of Sockets");
    assert_eq!(paper_v["item"]["creators"][0]["family_name"], "Doe");
    assert_eq!(paper_v["item"]["abstract_text"], "A paper about sockets.");
    assert_eq!(paper_v["item"]["tags"][0], "sockets");
    assert!(paper_v["related"].is_array());
    assert!(paper_v["attachments"].is_array());
    assert_eq!(paper_v["annotations"]["count"], 1, "got: {paper_text}");
    assert_eq!(
        paper_v["annotations"]["recent"][0]["text"],
        "an important span"
    );

    p.child.kill().await.ok();
}
