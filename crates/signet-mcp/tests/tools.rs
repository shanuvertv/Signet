//! The MCP server end to end: JSON-RPC in, the real store underneath, and over a real socket.

use std::sync::Arc;

use serde_json::{Value, json};
use signet_core::App;
use signet_mcp::Server;
use signet_store::{FolderKind, MessageQuery, NewAccount, NewMessage, Protocol, Recipient, Security, Signature};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A store with a Procurement mailbox, its Outlook-style signature and one customer message.
fn setup(tag: &str) -> (TempDir, Arc<App>, i64) {
    let dir = std::env::temp_dir().join(format!("signet-mcp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = App::open(&dir).unwrap();
    let account = app
        .add_account(
            NewAccount {
                display_name: "Procurement".into(),
                email: format!("procurement-{tag}@usr.example"),
                pop_host: "mail.invalid".into(),
                pop_port: 995,
                pop_security: Security::Tls,
                pop_user: format!("procurement-{tag}"),
                smtp_host: "mail.invalid".into(),
                smtp_port: 587,
                smtp_security: Security::Starttls,
                smtp_user: "p".into(),
                leave_on_server: true,
                delete_after_days: None,
                poll_minutes: 5,
                signature: String::new(),
                protocol: Protocol::Pop3,
            },
            "pw",
        )
        .unwrap();
    app.save_signature(Signature {
        id: 0,
        name: "Procurement".into(),
        body: "Murshida Mahamood\nProcurement Manager".into(),
        html: "<p><b>Murshida Mahamood</b></p><p>Procurement Manager</p>".into(),
        is_default: false,
        sort_order: 0,
        account_id: Some(account),
    })
    .unwrap();
    let inbox = app.store().folder_id(account, FolderKind::Inbox).unwrap();
    app.store()
        .insert_message(&NewMessage {
            account_id: account,
            folder_id: inbox,
            thread_id: "q".into(),
            from_name: "Amir Rahman".into(),
            from_addr: "amir@customer.test".into(),
            subject: "Quote for 40 downlights".into(),
            date_utc: 1_700_000_000,
            received_utc: 1_700_000_000,
            body_text: "Could you price 40 of the 12W downlights please?".into(),
            preview_text: "Could you price".into(),
            recipients: vec![Recipient { kind: "to".into(), name: String::new(), addr: "procurement@usr.example".into() }],
            rfc822_message_id: Some("<q1@customer.test>".into()),
            ..Default::default()
        })
        .unwrap();
    (TempDir(dir), Arc::new(app), account)
}

fn call(server: &Server, name: &str, arguments: Value) -> Value {
    let reply = server
        .handle(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .unwrap();
    reply["result"].clone()
}

#[test]
fn an_assistant_reads_the_inbox_and_leaves_a_reply_as_a_draft_it_cannot_send() {
    let (_d, app, account) = setup("flow");
    let server = Server::new(app.clone());

    let init = server
        .handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }))
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(server.handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    let tools = server.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(!names.iter().any(|n| n.contains("send")), "a send tool crept in: {names:?}");

    let found = call(&server, "search_mail", json!({ "mailbox": "procurement" }));
    let msg = &found["structuredContent"]["messages"][0];
    assert_eq!(msg["from"], "Amir Rahman <amir@customer.test>");
    assert_eq!(msg["mailbox"], "Procurement");
    let id = msg["id"].as_i64().unwrap();

    let read = call(&server, "read_message", json!({ "id": id }));
    assert!(read["structuredContent"]["body"].as_str().unwrap().contains("12W downlights"));

    let saved = call(&server, "draft_reply", json!({ "message_id": id, "body": "Dear Amir,\nWe will quote by Friday." }));
    assert_eq!(saved["isError"], Value::Null, "{saved}");
    assert_eq!(saved["structuredContent"]["saved_in"], "Procurement › Drafts");

    // In Drafts, from the receiving mailbox: text, then its signature, then the quoted original.
    let drafts = app
        .list_messages(MessageQuery { account_id: Some(account), folder_kind: Some(FolderKind::Drafts), limit: 10, ..Default::default() })
        .unwrap();
    assert_eq!(drafts.len(), 1);
    let draft = app.load_draft(drafts[0].id).unwrap();
    assert_eq!(draft.account_id, account);
    assert_eq!(draft.to, vec!["amir@customer.test"]);
    let html = draft.body_html.unwrap();
    let (text, sig, quote) = (
        html.find("We will quote by Friday").unwrap(),
        html.find("signet-signature").unwrap(),
        html.find("signet-quote").unwrap(),
    );
    assert!(text < sig && sig < quote, "{html}");
    assert!(html.contains("Procurement Manager"));

    // Nothing was queued to go out.
    assert!(app.scheduled_messages().unwrap().is_empty());
}

#[test]
fn mistakes_come_back_as_tool_errors_the_assistant_can_read() {
    let (_d, app, _) = setup("errors");
    let server = Server::new(app);
    let r = call(&server, "search_mail", json!({ "mailbox": "Nowhere" }));
    assert_eq!(r["isError"], true);
    assert!(r["content"][0]["text"].as_str().unwrap().contains("list_mailboxes"));
    let r = call(&server, "draft_message", json!({ "from": "Procurement", "to": [], "subject": "x", "body": "y" }));
    assert_eq!(r["isError"], true);
    let r = server.handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" })).unwrap();
    assert_eq!(r["error"]["code"], -32601);
}

async fn post(port: u16, path: &str, body: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).await.unwrap();
    s.shutdown().await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn over_http_only_the_secret_url_answers() {
    let (_d, app, _) = setup("http");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = signet_mcp::new_token();
    tokio::spawn(signet_mcp::serve_http(Arc::new(Server::new(app)), listener, token.clone()));

    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    assert!(post(port, "/mcp/wrong", list).await.starts_with("HTTP/1.1 404"));
    assert!(post(port, "/mcp", list).await.starts_with("HTTP/1.1 404"));

    let ok = post(port, &format!("/mcp/{token}"), list).await;
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    assert!(ok.contains("draft_reply"));

    let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert!(post(port, &format!("/mcp/{token}"), note).await.starts_with("HTTP/1.1 202"));
}
