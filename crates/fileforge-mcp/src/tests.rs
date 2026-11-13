use super::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

struct Client {
    reader: BufReader<ReadHalf<DuplexStream>>,
    writer: WriteHalf<DuplexStream>,
    task: tokio::task::JoinHandle<Result<(), String>>,
}
impl Client {
    fn new(server: Server) -> Self {
        let (client, transport) = tokio::io::duplex(2 * MAX_FRAME_BYTES);
        let (read, write) = tokio::io::split(transport);
        let task = tokio::spawn(serve_io(server, read, write));
        let (read, writer) = tokio::io::split(client);
        Self {
            reader: BufReader::new(read),
            writer,
            task,
        }
    }
    async fn send(&mut self, value: Value) {
        let mut bytes = serde_json::to_vec(&value).unwrap();
        bytes.push(b'\n');
        self.writer.write_all(&bytes).await.unwrap();
    }
    async fn response(&mut self) -> Value {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(3), self.reader.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0, "unexpected EOF");
        assert!(n <= MAX_RESPONSE_BYTES);
        // Any banner, raw content or diagnostic on the output stream fails here.
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["jsonrpc"], "2.0");
        value
    }
    async fn initialize(&mut self) {
        self.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"protocol-test","version":"1"}}})).await;
        let value = self.response().await;
        assert_eq!(value["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(value["result"]["serverInfo"]["name"], "fileforge");
        assert_eq!(
            value["result"]["serverInfo"]["version"],
            env!("CARGO_PKG_VERSION")
        );
        assert!(value["result"]["capabilities"]["tools"].is_object());
        assert!(value["result"]["capabilities"].get("resources").is_none());
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await;
    }
    async fn call(&mut self, name: &str, args: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).await;
        self.response().await
    }
    async fn finish(mut self) {
        self.writer.shutdown().await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(3), self.task)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_ok(), "{result:?}");
        let mut tail = String::new();
        assert_eq!(self.reader.read_line(&mut tail).await.unwrap(), 0);
    }
}
fn run(f: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(f)
}
fn server(root: &Path) -> Server {
    Server::new(root, DEFAULT_MAX_BYTES).unwrap()
}

#[test]
fn protocol_initialize_list_call_errors_and_eof() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample.txt"), b"hello").unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        client
            .send(json!({"jsonrpc":"2.0","id":"list","method":"tools/list"}))
            .await;
        let list = client.response().await;
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 10);
        for tool in tools {
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
        }
        let caps = client.call("fileforge_capabilities", json!({})).await;
        let caps = &caps["result"]["structuredContent"];
        assert_eq!(caps["schema_version"], fileforge_core::SCHEMA_VERSION);
        assert_eq!(caps["max_session_messages"], 256);
        assert_eq!(caps["extraction"], true);
        assert_eq!(caps["pdf_extraction"], true);
        assert_eq!(caps["rendering"], false);
        let inspect = client
            .call(
                "fileforge_inspect",
                json!({"input":"sample.txt","sha256":true}),
            )
            .await;
        assert_eq!(inspect["result"]["isError"], false);
        assert_eq!(
            inspect["result"]["structuredContent"]["input"]["sha256"],
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let text = inspect["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(text).unwrap(),
            inspect["result"]["structuredContent"]
        );
        let plan = client
            .call(
                "fileforge_plan",
                json!({"input":"sample.txt","target":"pdf"}),
            )
            .await;
        assert_eq!(plan["result"]["structuredContent"]["status"], "unsupported");
        assert_eq!(plan["result"]["isError"], true);
        let unknown = client.call("shell", json!({})).await;
        assert_eq!(unknown["error"]["code"], -32602);
        let extra = client
            .call(
                "fileforge_inspect",
                json!({"input":"sample.txt","root":"/"}),
            )
            .await;
        assert_eq!(extra["error"]["code"], -32602);
        let missing = client.call("fileforge_inspect", json!({})).await;
        assert_eq!(missing["error"]["code"], -32602);
        assert_eq!(
            std::fs::read(root.path().join("sample.txt")).unwrap(),
            b"hello"
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        client.finish().await;
    });
}

#[cfg(any(unix, windows))]
#[test]
fn document_tool_reads_pdf_with_explicit_consent_and_optional_sections() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let pdf =
            include_bytes!("../../../experiments/extraction-supervisor/tests/fixtures/sample.pdf");
        std::fs::write(root.path().join("sample.pdf"), pdf).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let denied = client
            .call(
                "fileforge_document",
                json!({"input":"sample.pdf","accept_stored_content":false}),
            )
            .await;
        assert_eq!(denied["error"]["code"], -32602);
        for include in [false, true] {
            let response = client.call("fileforge_document", json!({"input":"sample.pdf","accept_stored_content":true,"include_sections":include})).await;
            assert_eq!(response["result"]["isError"], false);
            let report = &response["result"]["structuredContent"];
            assert_eq!(report["format"], "pdf");
            assert_eq!(report["pages"], 1);
            assert!(report.get("pages_selected").is_none());
            assert!(report["text"].as_str().unwrap().contains("MARKER_PDF_731"));
            assert_eq!(
                report["sections"].as_array().unwrap().len(),
                usize::from(include)
            );
        }
        for (pages, expected_error) in [("1", false), ("2", true)] {
            let response = client
                .call(
                    "fileforge_document",
                    json!({"input":"sample.pdf","accept_stored_content":true,"pages":pages}),
                )
                .await;
            assert_eq!(response["result"]["isError"], expected_error);
            let report = &response["result"]["structuredContent"];
            if expected_error {
                assert_eq!(report["exit_code"], 2);
                assert_eq!(
                    report["diagnostics"][0]["code"],
                    "invalid_pdf_page_selection"
                );
            } else {
                assert_eq!(report["pages_selected"], json!([1]));
                assert_eq!(report["sections"], json!([]));
                assert!(report["text"].as_str().unwrap().contains("MARKER_PDF_731"));
            }
        }
    });
}

#[cfg(any(unix, windows))]
#[test]
fn document_info_tool_counts_and_samples_without_returning_stored_text() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let pdf =
            include_bytes!("../../../experiments/extraction-supervisor/tests/fixtures/sample.pdf");
        std::fs::write(root.path().join("sample.pdf"), pdf).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let response = client
            .call(
                "fileforge_document_info",
                json!({"input":"sample.pdf","sha256":true}),
            )
            .await;
        assert_eq!(response["result"]["isError"], false);
        let info = &response["result"]["structuredContent"]["document_info"];
        assert_eq!(info["pagination"]["count"], 1);
        assert_eq!(info["coverage"], "metadata_only");
        assert_eq!(info["sampled_pages"], json!([]));
        let digest = response["result"]["structuredContent"]["input"]["sha256"]
            .as_str()
            .unwrap();
        assert_eq!(digest, fileforge_core::sha256_bytes(pdf));
        let selected = client.call("fileforge_document", json!({"input":"sample.pdf","accept_stored_content":true,"sections_only":true,"pages":"1","expect_sha256":digest})).await;
        let selected = &selected["result"]["structuredContent"];
        assert_eq!(selected["text"], "");
        assert_eq!(selected["input"]["sha256"], digest);
        assert_eq!(selected["sections"][0]["name"], "Page 1");
        let stale = client.call("fileforge_document", json!({"input":"sample.pdf","accept_stored_content":true,"sections_only":true,"pages":"1","expect_sha256":"0".repeat(64)})).await;
        assert_eq!(stale["result"]["isError"], true);
        assert_eq!(
            stale["result"]["structuredContent"]["diagnostics"][0]["code"],
            "document_source_changed"
        );
        let sampled = client
            .call(
                "fileforge_document_info",
                json!({"input":"sample.pdf", "sample_pages":"1"}),
            )
            .await;
        let info = &sampled["result"]["structuredContent"]["document_info"];
        assert_eq!(info["coverage"], "sample_only");
        assert_eq!(info["sampled_pages"][0]["status"], "has_stored_text");
        assert!(!sampled.to_string().contains("MARKER_PDF_731"));
    });
}

#[cfg(any(unix, windows))]
#[test]
fn partial_pdf_reports_keep_surviving_results_and_mark_failed_pages() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let contents = "BT /F1 12 Tf (surviving first page) Tj ET";
        let content = format!(
            "<< /Length {} >>\nstream\n{contents}\nendstream",
            contents.len()
        );
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 7 0 R >> >> >>",
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
            &content,
            "<< /Length 1 /Filter /DCTDecode >>\nstream\nx\nendstream",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ];
        let mut pdf = "%PDF-1.7\n".to_string();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 8\n0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        ));
        std::fs::write(root.path().join("partial.pdf"), pdf).unwrap();
        std::fs::write(root.path().join("sample.txt"), "hello").unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;

        for (pages, partial, expected_status, expected_error) in [
            ("1-2", false, "failed", true),
            ("1-2", true, "partial", false),
            ("2", true, "failed", true),
        ] {
            let response = client
                .call(
                    "fileforge_document",
                    json!({"input":"partial.pdf", "accept_stored_content":true,
                        "pages":pages, "allow_partial_pdf_pages":partial, "include_sections":true}),
                )
                .await;
            assert_eq!(response["result"]["isError"], expected_error);
            let report = &response["result"]["structuredContent"];
            assert_eq!(report["status"], expected_status);
            if expected_status == "partial" {
                assert_eq!(report["exit_code"], 5);
                assert_eq!(report["pages"], 2);
                assert_eq!(report["pages_selected"], json!([1, 2]));
                assert_eq!(report["pages_undecodable"], json!([2]));
                assert_eq!(report["page_diagnostics"][0]["page"], 2);
                assert_eq!(report["sections"][0]["name"], "Page 1");
                assert_eq!(report["text"], "surviving first page");
            }
        }
        let response = client
            .call(
                "fileforge_document_info",
                json!({"input":"partial.pdf", "sample_pages":"1-2"}),
            )
            .await;
        assert_eq!(response["result"]["isError"], false);
        let report = &response["result"]["structuredContent"];
        assert_eq!(report["status"], "partial");
        assert_eq!(report["exit_code"], 5);
        assert_eq!(report["document_info"]["pagination"]["count"], 2);
        assert_eq!(
            report["document_info"]["sampled_pages"][1]["status"],
            "decode_failed"
        );
        assert!(!response.to_string().contains("surviving first page"));

        let wrong_format = client
            .call(
                "fileforge_document",
                json!({"input":"sample.txt", "accept_stored_content":true, "allow_partial_pdf_pages":true}),
            )
            .await;
        assert_eq!(wrong_format["result"]["isError"], true);
        assert_eq!(
            wrong_format["result"]["structuredContent"]["diagnostics"][0]["code"],
            "invalid_arguments"
        );
    });
}

#[test]
fn security_relative_paths_and_links() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), b"private").unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for input in [
            "../secret",
            "/etc/passwd",
            "C:\\secret",
            "https://example.com/file",
            "a/../secret",
            "\\\\host\\share",
            "",
            "./",
        ] {
            let value = client
                .call("fileforge_inspect", json!({"input":input}))
                .await;
            assert_eq!(value["error"]["code"], -32602, "{input}");
        }
        let value = client
            .call(
                "fileforge_inspect",
                json!({"input":"a".repeat(MAX_PATH_BYTES+1)}),
            )
            .await;
        assert_eq!(value["error"]["code"], -32602);
        let value = client
            .call(
                "fileforge_inspect",
                json!({"input":{"encoding":"unix_bytes_hex","value":"ff"}}),
            )
            .await;
        assert_eq!(value["error"]["code"], -32602);
        // No URI decoding: this remains a filename, not parent traversal.
        let value = client
            .call("fileforge_inspect", json!({"input":"%2e%2e/secret"}))
            .await;
        assert_eq!(value["result"]["isError"], true);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path().join("secret"), root.path().join("link"))
                .unwrap();
            let value = client
                .call("fileforge_inspect", json!({"input":"link"}))
                .await;
            assert_eq!(value["result"]["isError"], true);
            assert!(!value.to_string().contains("private"));
            let value = client
                .call("fileforge_extract", json!({"input":"link","format":"text"}))
                .await;
            assert_eq!(value["result"]["isError"], true);
            assert!(!value.to_string().contains("private"));
        }
        client.finish().await;
    });
}

#[test]
fn malformed_and_oversized_frames_are_discarded() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        client.writer.write_all(b"not json\n\n").await.unwrap();
        let mut huge = vec![b'x'; MAX_FRAME_BYTES + 1];
        huge.push(b'\n');
        client.writer.write_all(&huge).await.unwrap();
        client
            .send(json!({"jsonrpc":"2.0","id":7,"method":"ping"}))
            .await;
        let reply = client.response().await;
        assert_eq!(reply["id"], 7);
        assert!(reply["result"].is_object());
        client.finish().await;
    });
}

#[test]
fn session_quota_is_enforced_after_last_admitted_response() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for n in 2..MAX_SESSION_MESSAGES {
            client
                .send(json!({"jsonrpc":"2.0","id":n,"method":"ping"}))
                .await;
            assert_eq!(client.response().await["id"], n);
        }
        client
            .send(json!({"jsonrpc":"2.0","id":999,"method":"ping"}))
            .await;
        let mut line = String::new();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), client.reader.read_line(&mut line))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        assert!(client.task.await.unwrap().is_ok());
    });
}

#[test]
fn first_message_requires_initialize() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client
            .send(json!({"jsonrpc":"2.0","id":0,"method":"tools/list"}))
            .await;
        let mut line = String::new();
        assert_eq!(client.reader.read_line(&mut line).await.unwrap(), 0);
        assert!(client.task.await.unwrap().is_err());
    });
}

#[test]
fn busy_is_bounded_and_cancellation_does_not_release_worker_permit() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let server = server(root.path());
        let permit = server.worker.clone().try_acquire_owned().unwrap();
        let mut client = Client::new(server.clone());
        client.initialize().await;
        let value = client
            .call("fileforge_inspect", json!({"input":"sample"}))
            .await;
        assert_eq!(value["result"]["structuredContent"]["code"], "busy");
        client.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}})).await;
        let value = client
            .call("fileforge_inspect", json!({"input":"sample"}))
            .await;
        assert_eq!(value["result"]["structuredContent"]["code"], "busy");
        drop(permit);
        let value = client
            .call("fileforge_inspect", json!({"input":"sample"}))
            .await;
        assert_ne!(value["result"]["structuredContent"]["code"], "busy");
        client.finish().await;
    });
}

#[test]
fn serialized_budget_and_policy_caps() {
    assert!(
        serde_json::to_writer(CappedCounter { used: 0, cap: 2 }, &json!({"large":"value"}))
            .is_err()
    );
    let root = tempfile::tempdir().unwrap();
    assert!(Server::new(root.path(), 0).is_err());
    assert!(Server::new(root.path(), DEFAULT_MAX_BYTES + 1).is_err());
}

#[test]
fn pre_initialize_ping_is_supported() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client
            .send(json!({"jsonrpc":"2.0","id":9,"method":"ping"}))
            .await;
        assert_eq!(client.response().await["id"], 9);
        client.initialize().await;
        client.finish().await;
    });
}

#[test]
fn cancelled_running_job_retains_permit_and_emits_no_response() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample"), b"hello").unwrap();
        let mut server = server(root.path());
        let (release, rx) = std::sync::mpsc::channel();
        let gate = Arc::new(TestGate {
            started: tokio::sync::Notify::new(),
            release: std::sync::Mutex::new(rx),
        });
        server.gate = Some(gate.clone());
        let worker = server.worker.clone();
        let mut client = Client::new(server);
        client.initialize().await;
        client.send(json!({"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"fileforge_extract","arguments":{"input":"sample","format":"text"}}})).await;
        tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
            .await
            .unwrap();
        client.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":50}})).await;
        let busy = client
            .call("fileforge_inspect", json!({"input":"sample"}))
            .await;
        assert_eq!(busy["result"]["structuredContent"]["code"], "busy");
        assert_eq!(worker.available_permits(), 0);
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while worker.available_permits() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        client
            .send(json!({"jsonrpc":"2.0","id":51,"method":"ping"}))
            .await;
        assert_eq!(client.response().await["id"], 51);
        // EOF and empty tail also prove no late response for cancelled id 50.
        client.finish().await;
    });
}

#[test]
fn extract_plain_text_and_explicit_delimiters_are_read_only() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (name, format, bytes) in [
            ("sample.txt", "text", "\u{feff}Hello 雪\r\n"),
            ("sample.csv", "csv", "name,value\n雪,42\n"),
            ("sample.tsv", "tsv", "name\tvalue\n雪\t42\n"),
        ] {
            std::fs::write(root.path().join(name), bytes).unwrap();
            let value = client
                .call("fileforge_extract", json!({"input":name,"format":format}))
                .await;
            assert_eq!(value["result"]["isError"], false, "{value}");
            let report = &value["result"]["structuredContent"];
            assert_eq!(report["status"], "success");
            assert_eq!(report["outputs"], json!([]));
            if format == "text" {
                assert_eq!(report["document"]["text"], "Hello 雪\r\n");
                assert_eq!(report["document"]["has_utf8_bom"], true);
            } else {
                assert_eq!(report["table"]["rows"][1][0], "雪");
                assert_eq!(report["table"]["rows"][1][1], "42");
            }
            assert_eq!(
                std::fs::read(root.path().join(name)).unwrap(),
                bytes.as_bytes()
            );
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 3);
        client.finish().await;
    });
}

#[test]
fn extract_office_requires_explicit_per_request_consent_and_preserves_warnings() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let fixtures: [(&str, &[u8], &str); 3] = [
            (
                "docx",
                include_bytes!("../tests/fixtures/ordinary.docx"),
                "Hello stored document",
            ),
            (
                "xlsx",
                include_bytes!("../tests/fixtures/ordinary.xlsx"),
                "Hello stored cell",
            ),
            (
                "pptx",
                include_bytes!("../tests/fixtures/ordinary.pptx"),
                "Hello stored slide",
            ),
        ];
        for (format, bytes, expected) in fixtures {
            let name = format!("ordinary.{format}");
            // Even a nonexistent input must fail consent before file access.
            for consent in [json!({}), json!({"accept_stored_content":false})] {
                let mut args = json!({"input":name,"format":format});
                args.as_object_mut()
                    .unwrap()
                    .extend(consent.as_object().unwrap().clone());
                let value = client.call("fileforge_extract", args).await;
                assert_eq!(value["error"]["code"], -32602);
            }
            std::fs::write(root.path().join(&name), bytes).unwrap();
            let value = client
                .call(
                    "fileforge_extract",
                    json!({
                        "input":name,"format":format,"accept_stored_content":true
                    }),
                )
                .await;
            assert_eq!(value["result"]["isError"], false, "{value}");
            let report = &value["result"]["structuredContent"];
            assert!(report.to_string().contains(expected));
            assert!(!report["notices"].as_array().unwrap().is_empty());
            assert_eq!(report["outputs"], json!([]));
            if format == "xlsx" {
                assert_eq!(report["workbook"]["calculation_performed"], false);
                assert_eq!(report["workbook"]["sheets"][0]["visibility"], "hidden");
            }
            if format == "pptx" {
                assert_eq!(report["presentation"]["slides"][0]["hidden"], true);
            }
            // Consent is not session state.
            let denied = client
                .call("fileforge_extract", json!({"input":name,"format":format}))
                .await;
            assert_eq!(denied["error"]["code"], -32602);
            assert_eq!(std::fs::read(root.path().join(&name)).unwrap(), bytes);
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 3);
        client.finish().await;
    });
}

#[test]
fn extract_rejects_unsupported_arguments_and_oversized_reports_without_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample.txt"), "x".repeat(MAX_REPORT_BYTES)).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for args in [
            json!({"input":"sample.txt"}),
            json!({"input":"sample.txt","format":"pdf"}),
            json!({"input":"sample.txt","format":"auto"}),
            json!({"input":"sample.txt","format":"text","output":"out.txt"}),
            json!({"input":"sample.txt","format":"docx","accept_stored_content":"true"}),
            json!({"input":"../sample.txt","format":"text"}),
        ] {
            let value = client.call("fileforge_extract", args).await;
            assert_eq!(value["error"]["code"], -32602);
        }
        let value = client
            .call(
                "fileforge_extract",
                json!({"input":"sample.txt","format":"text"}),
            )
            .await;
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(value["result"]["structuredContent"]["code"], "report_limit");
        assert!(value["result"]["structuredContent"]
            .get("document")
            .is_none());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        client.finish().await;
    });
}

#[test]
fn extract_obeys_launch_input_limit_and_single_worker_limit() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample.txt"), b"hello").unwrap();
        let server = Server::new(root.path(), 4).unwrap();
        let permit = server.worker.clone().try_acquire_owned().unwrap();
        let mut client = Client::new(server);
        client.initialize().await;
        let busy = client
            .call(
                "fileforge_extract",
                json!({"input":"sample.txt","format":"text"}),
            )
            .await;
        assert_eq!(busy["result"]["structuredContent"]["code"], "busy");
        drop(permit);
        let value = client
            .call(
                "fileforge_extract",
                json!({"input":"sample.txt","format":"text"}),
            )
            .await;
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["structuredContent"]["document"],
            Value::Null
        );
        client.finish().await;
    });
}

#[test]
fn text_tool_schemas_and_default_reports_match_core() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample"), "hello 雪 hello").unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        client
            .send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .await;
        let list = client.response().await;
        let tools = list["result"]["tools"].as_array().unwrap();
        let read = tools
            .iter()
            .find(|t| t["name"] == "fileforge_read_text")
            .unwrap();
        let search = tools
            .iter()
            .find(|t| t["name"] == "fileforge_search_text")
            .unwrap();
        assert_eq!(
            read["inputSchema"]["properties"]["length"]["maximum"],
            text_window::MAX_LENGTH
        );
        assert_eq!(
            read["inputSchema"]["properties"]["length"]["default"],
            text_window::DEFAULT_LENGTH
        );
        assert_eq!(
            search["inputSchema"]["properties"]["max_results"]["maximum"],
            text_search::MAX_RESULTS
        );
        assert_eq!(
            search["inputSchema"]["properties"]["scan_bytes"]["default"],
            text_search::DEFAULT_SCAN_BYTES
        );
        let caps = client.call("fileforge_capabilities", json!({})).await;
        let caps = &caps["result"]["structuredContent"];
        assert_eq!(caps["tools"].as_array().unwrap().len(), 10);
        assert_eq!(caps["text_windows"], true);
        assert_eq!(caps["literal_text_search"], true);
        assert_eq!(caps["text_limits"]["max_input_bytes"], DEFAULT_MAX_BYTES);
        assert_eq!(caps["text_limits"]["max_report_bytes"], MAX_REPORT_BYTES);
        for (name, args, field) in [
            ("fileforge_read_text", json!({"input":"sample"}), "page"),
            (
                "fileforge_search_text",
                json!({"input":"sample","literal":"hello"}),
                "search",
            ),
        ] {
            let value = client.call(name, args).await;
            assert_eq!(value["result"]["isError"], false, "{value}");
            let report = &value["result"]["structuredContent"];
            assert_eq!(report[field]["entire_source_validated"], false);
            assert_eq!(report["outputs"], json!([]));
            assert_eq!(
                serde_json::from_str::<Value>(
                    value["result"]["content"][0]["text"].as_str().unwrap()
                )
                .unwrap(),
                *report
            );
            let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
            let core = if field == "page" {
                serde_json::to_value(text_window::read(
                    &policy,
                    Path::new("sample"),
                    0,
                    text_window::DEFAULT_LENGTH,
                ))
                .unwrap()
            } else {
                serde_json::to_value(text_search::search(
                    &policy,
                    Path::new("sample"),
                    "hello",
                    0,
                    text_search::DEFAULT_SCAN_BYTES,
                    text_search::DEFAULT_RESULTS,
                ))
                .unwrap()
            };
            assert_eq!(report[field], core[field]);
        }
        client.finish().await;
    });
}

#[test]
fn text_window_pagination_preserves_bom_unicode_and_eof() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let source = "\u{feff}雪😀\r\nhello雪";
        std::fs::write(root.path().join("sample"), source).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let mut offset = 0;
        let mut text = String::new();
        let mut pages = 0;
        loop {
            let value = client
                .call(
                    "fileforge_read_text",
                    json!({"input":"sample","offset":offset,"length":4}),
                )
                .await;
            assert_eq!(value["result"]["isError"], false, "{value}");
            let page = &value["result"]["structuredContent"]["page"];
            assert_eq!(page["start_byte"], offset);
            assert_eq!(page["initial_bom_removed"], offset == 0);
            text.push_str(page["text"].as_str().unwrap());
            pages += 1;
            assert!(pages < 20);
            match page["next_offset"].as_u64() {
                Some(next) => {
                    assert!(next > offset);
                    offset = next;
                }
                None => {
                    assert_eq!(page["end_of_file"], true);
                    break;
                }
            }
        }
        assert_eq!(text, source.strip_prefix('\u{feff}').unwrap());
        let eof = client
            .call(
                "fileforge_read_text",
                json!({"input":"sample","offset":source.len(),"length":4}),
            )
            .await;
        assert_eq!(eof["result"]["isError"], false);
        assert_eq!(eof["result"]["structuredContent"]["page"]["text"], "");
        assert_eq!(
            std::fs::read_to_string(root.path().join("sample")).unwrap(),
            source
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        client.finish().await;
    });
}

#[test]
fn text_search_scan_and_truncated_match_continuations_are_distinct() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let source = "\u{feff}雪aaa雪aaa雪aaa";
        std::fs::write(root.path().join("sample"), source).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let mut offset = 0;
        let mut found = Vec::new();
        for _ in 0..30 {
            let value = client
                .call(
                    "fileforge_search_text",
                    json!({"input":"sample","literal":"aaa雪","offset":offset,"scan_bytes":9}),
                )
                .await;
            assert_eq!(value["result"]["isError"], false, "{value}");
            let search = &value["result"]["structuredContent"]["search"];
            found.extend(
                search["matches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m["start_byte"].as_u64().unwrap()),
            );
            assert!(search.get("literal").is_none());
            assert!(search.get("text").is_none());
            match search["next_offset"].as_u64() {
                Some(next) => {
                    assert!(next > offset);
                    offset = next;
                }
                None => break,
            }
        }
        assert_eq!(
            found,
            source
                .match_indices("aaa雪")
                .map(|(i, _)| i as u64)
                .collect::<Vec<_>>()
        );
        std::fs::write(root.path().join("overlap"), "aaaaa").unwrap();
        let first = client
            .call(
                "fileforge_search_text",
                json!({"input":"overlap","literal":"aaa","max_results":1}),
            )
            .await;
        let search = &first["result"]["structuredContent"]["search"];
        assert_eq!(search["total_matches_in_scan"], 3);
        assert_eq!(search["results_truncated"], true);
        assert_eq!(search["first_omitted_match_start"], 1);
        assert!(search["next_offset"].is_null());
        let second = client
            .call(
                "fileforge_search_text",
                json!({"input":"overlap","literal":"aaa","offset":1}),
            )
            .await;
        assert_eq!(
            second["result"]["structuredContent"]["search"]["matches"],
            json!([{"start_byte":1,"end_byte":4},{"start_byte":2,"end_byte":5}])
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("sample")).unwrap(),
            source
        );
        client.finish().await;
    });
}

#[test]
fn text_tools_reject_invalid_arguments_and_policy_overrides() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (name, base, invalids) in [
            (
                "fileforge_read_text",
                json!({"input":"missing"}),
                vec![
                    json!({"length":3}),
                    json!({"length":1048577}),
                    json!({"length":null}),
                    json!({"length":4.5}),
                ],
            ),
            (
                "fileforge_search_text",
                json!({"input":"missing","literal":"雪"}),
                vec![
                    json!({"literal":""}),
                    json!({"literal":"雪".repeat(1366)}),
                    json!({"scan_bytes":5}),
                    json!({"scan_bytes":16777217}),
                    json!({"max_results":0}),
                    json!({"max_results":1001}),
                    json!({"max_results":null}),
                ],
            ),
        ] {
            for change in invalids.into_iter().chain([
                json!({"root":"/"}),
                json!({"output":"out"}),
                json!({"max_bytes":999}),
                json!({"accept_stored_content":true}),
                json!({"offset":-1}),
                json!({"offset":null}),
                json!({"offset":1.5}),
                json!({"input":"../escape"}),
                json!({"input":"/absolute"}),
                json!({"input":"a\\b"}),
                json!({"input":"https://example.invalid"}),
            ]) {
                let mut args = base.clone();
                args.as_object_mut()
                    .unwrap()
                    .extend(change.as_object().unwrap().clone());
                let value = client.call(name, args).await;
                assert_eq!(value["error"]["code"], -32602, "{value}");
            }
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        client.finish().await;
    });
}

#[test]
fn text_tools_encoding_input_limits_and_report_limits_fail_without_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("bad"), b"aaa\xff").unwrap();
        std::fs::write(root.path().join("unicode"), "雪hello").unwrap();
        std::fs::write(root.path().join("large"), "x".repeat(20)).unwrap();
        let mut client = Client::new(Server::new(root.path(), 10).unwrap());
        client.initialize().await;
        for (name, extra, field) in [
            ("fileforge_read_text", json!({"length":4}), "page"),
            (
                "fileforge_search_text",
                json!({"literal":"a","max_results":1}),
                "search",
            ),
        ] {
            for (input, offset) in [
                ("bad", 0),
                ("unicode", 1),
                ("large", 0),
                ("unicode", u64::MAX),
                ("missing", 0),
            ] {
                let mut args = extra.clone();
                args["input"] = json!(input);
                args["offset"] = json!(offset);
                let value = client.call(name, args).await;
                assert_eq!(value["result"]["isError"], true, "{value}");
                assert!(value["result"]["structuredContent"][field].is_null());
            }
        }
        let control = client
            .call(
                "fileforge_search_text",
                json!({"input":"unicode","literal":"\u{0000}"}),
            )
            .await;
        assert_eq!(control["result"]["isError"], true);
        assert!(control["result"]["structuredContent"]["search"].is_null());
        client.finish().await;
        // Valid text with heavy JSON escaping can exceed the unchanged report cap.
        std::fs::write(
            root.path().join("escaped"),
            "\t".repeat(text_window::DEFAULT_LENGTH),
        )
        .unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let value = client
            .call("fileforge_read_text", json!({"input":"escaped"}))
            .await;
        assert_eq!(value["result"]["structuredContent"]["code"], "report_limit");
        assert!(value["result"]["structuredContent"].get("page").is_none());
        let smaller = client
            .call("fileforge_read_text", json!({"input":"escaped","length":4}))
            .await;
        assert_eq!(smaller["result"]["isError"], false);
        assert_eq!(
            smaller["result"]["structuredContent"]["page"]["next_offset"],
            4
        );
        client.finish().await;
    });
}

#[test]
fn text_tools_busy_and_running_cancellation_keep_worker_permit() {
    for (name, args) in [
        ("fileforge_read_text", json!({"input":"sample","length":4})),
        (
            "fileforge_search_text",
            json!({"input":"sample","literal":"hello"}),
        ),
    ] {
        run(async {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("sample"), "hello").unwrap();
            let mut server = server(root.path());
            let (release, rx) = std::sync::mpsc::channel();
            let gate = Arc::new(TestGate {
                started: tokio::sync::Notify::new(),
                release: std::sync::Mutex::new(rx),
            });
            server.gate = Some(gate.clone());
            let worker = server.worker.clone();
            let mut client = Client::new(server);
            client.initialize().await;
            client.send(json!({"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":name,"arguments":args}})).await;
            tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
                .await
                .unwrap();
            client.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":50}})).await;
            for (other, arguments) in [
                ("fileforge_read_text", json!({"input":"sample"})),
                (
                    "fileforge_search_text",
                    json!({"input":"sample","literal":"hello"}),
                ),
            ] {
                let busy = client.call(other, arguments).await;
                assert_eq!(busy["result"]["structuredContent"]["code"], "busy");
            }
            assert_eq!(worker.available_permits(), 0);
            let caps = client.call("fileforge_capabilities", json!({})).await;
            assert_eq!(caps["result"]["isError"], false);
            release.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                while worker.available_permits() == 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            client
                .send(json!({"jsonrpc":"2.0","id":51,"method":"ping"}))
                .await;
            assert_eq!(client.response().await["id"], 51);
            client.finish().await;
            assert_eq!(
                std::fs::read_to_string(root.path().join("sample")).unwrap(),
                "hello"
            );
        });
    }
}

#[test]
fn text_tools_empty_files_and_search_result_boundary() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("empty"), "").unwrap();
        std::fs::write(root.path().join("matches"), "a".repeat(1001)).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (name, args, field) in [
            ("fileforge_read_text", json!({"input":"empty"}), "page"),
            (
                "fileforge_search_text",
                json!({"input":"empty","literal":"a"}),
                "search",
            ),
        ] {
            let value = client.call(name, args).await;
            assert_eq!(value["result"]["isError"], false);
            assert_eq!(
                value["result"]["structuredContent"][field]["end_of_file"],
                true
            );
            assert!(value["result"]["structuredContent"][field]["next_offset"].is_null());
        }
        let value = client
            .call(
                "fileforge_search_text",
                json!({"input":"matches","literal":"a","max_results":1000}),
            )
            .await;
        assert_eq!(value["result"]["isError"], false);
        let search = &value["result"]["structuredContent"]["search"];
        assert_eq!(search["matches"].as_array().unwrap().len(), 1000);
        assert_eq!(search["first_omitted_match_start"], 1000);
        assert_eq!(search["results_truncated"], true);
        client.finish().await;
    });
}

#[cfg(unix)]
#[test]
fn text_tools_reject_symlink_input_without_text_disclosure() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "not for this root").unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), root.path().join("link"))
            .unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (name, args, field) in [
            ("fileforge_read_text", json!({"input":"link"}), "page"),
            (
                "fileforge_search_text",
                json!({"input":"link","literal":"not"}),
                "search",
            ),
        ] {
            let value = client.call(name, args).await;
            assert_eq!(value["result"]["isError"], true);
            assert!(value["result"]["structuredContent"][field].is_null());
            assert!(!value.to_string().contains("not for this root"));
        }
        client.finish().await;
    });
}

fn assert_plan_metadata_only(value: &Value) {
    let report = &value["result"]["structuredContent"];
    assert_eq!(report["outputs"], json!([]));
    for key in [
        "conversion",
        "content",
        "document",
        "text",
        "html",
        "markdown",
        "output_sha256",
        "publication",
    ] {
        assert!(report.get(key).is_none(), "unexpected {key}: {report}");
    }
    assert!(!value.to_string().contains("private-plan-marker"));
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), *report);
}

#[test]
fn plan_explicit_six_routes_match_converter_metadata_without_content_or_writes() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
        for (format, source) in [
            (
                "text",
                "\u{feff}private-plan-marker 雪\r\n<ordinary>\t```\n",
            ),
            ("csv", "\u{feff}private-plan-marker,雪\r\nplain,last\n"),
            ("tsv", "\u{feff}private-plan-marker\t雪\r\nplain\tlast\n"),
        ] {
            for source in [source, ""] {
                std::fs::write(root.path().join("sample"), source).unwrap();
                for target in ["html", "md"] {
                    let value = client
                        .call(
                            "fileforge_plan",
                            json!({"input":"sample","format":format,"target":target}),
                        )
                        .await;
                    assert_eq!(value["result"]["isError"], false, "{value}");
                    assert_plan_metadata_only(&value);
                    let expected = match (format, target) {
                        ("text", _) => {
                            plain_text::convert(
                                &policy,
                                Path::new("sample"),
                                if target == "html" {
                                    plain_text::Target::Html
                                } else {
                                    plain_text::Target::Md
                                },
                            )
                            .report
                        }
                        (_, "html") => {
                            html::convert(
                                &policy,
                                Path::new("sample"),
                                if format == "csv" {
                                    delimited::Delimiter::Csv
                                } else {
                                    delimited::Delimiter::Tsv
                                },
                            )
                            .0
                        }
                        _ => {
                            delimited_markdown::convert(
                                &policy,
                                Path::new("sample"),
                                if format == "csv" {
                                    delimited::Delimiter::Csv
                                } else {
                                    delimited::Delimiter::Tsv
                                },
                                delimited_markdown::ValuePolicy::RejectFormulaLike,
                            )
                            .report
                        }
                    };
                    let expected = serde_json::to_value(expected).unwrap();
                    let report = &value["result"]["structuredContent"];
                    for key in [
                        "status",
                        "exit_code",
                        "engine",
                        "fidelity",
                        "warnings",
                        "losses",
                        "diagnostics",
                        "input",
                        "requested_target",
                    ] {
                        assert_eq!(report[key], expected[key], "{format}/{target}/{key}");
                    }
                }
                assert_eq!(
                    std::fs::read_to_string(root.path().join("sample")).unwrap(),
                    source
                );
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
            }
        }
        client.finish().await;
    });
}

#[test]
fn plan_schema_capabilities_and_missing_format_remain_compatible() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample"), "ordinary text").unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        client
            .send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .await;
        let list = client.response().await;
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 10);
        let schema = &tools
            .iter()
            .find(|t| t["name"] == "fileforge_plan")
            .unwrap()["inputSchema"];
        assert_eq!(schema["required"], json!(["input", "target"]));
        assert_eq!(
            schema["properties"]["format"]["enum"],
            json!(["text", "csv", "tsv"])
        );
        assert!(schema["properties"]["target"].get("enum").is_none());
        assert_eq!(schema["additionalProperties"], false);
        let caps = client.call("fileforge_capabilities", json!({})).await;
        let caps = &caps["result"]["structuredContent"];
        assert_eq!(caps["planning_formats"], json!(["text", "csv", "tsv"]));
        assert_eq!(
            caps["planning_targets"],
            json!(["html", "md", "csv", "tsv"])
        );
        assert_eq!(caps["planning_limits"]["max_input_bytes"], 4 * 1024 * 1024);
        assert_eq!(
            caps["planning_limits"]["max_generated_bytes"],
            16 * 1024 * 1024
        );
        assert_eq!(caps["max_report_bytes"], MAX_REPORT_BYTES);
        assert_eq!(caps["max_response_bytes"], MAX_RESPONSE_BYTES);
        assert_eq!(caps["conversion"], true);
        assert_eq!(caps["conversion_output"], true);
        assert_eq!(caps["publication"], false);
        for args in [
            json!({"input":"sample","target":"html"}),
            json!({"input":"sample","target":"md"}),
            json!({"input":"sample","target":"custom-label"}),
            json!({"input":"sample","format":"text","target":"custom-label"}),
        ] {
            let value = client.call("fileforge_plan", args.clone()).await;
            let expected = serde_json::to_value(plan(
                &Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap(),
                Path::new("sample"),
                args["target"].as_str().unwrap(),
            ))
            .unwrap();
            let report = &value["result"]["structuredContent"];
            assert_eq!(value["result"]["isError"], true);
            for key in [
                "status",
                "exit_code",
                "engine",
                "fidelity",
                "warnings",
                "losses",
                "diagnostics",
                "requested_target",
            ] {
                assert_eq!(report[key], expected[key]);
            }
            assert_plan_metadata_only(&value);
        }
        client.finish().await;
    });
}

#[test]
fn plan_rejects_invalid_formats_and_overrides_before_file_access() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for extra in [
            json!({"format":null}),
            json!({"format":"xlsx"}),
            json!({"format":"Text"}),
            json!({"format":false}),
            json!({"value_policy":"preserve"}),
            json!({"output":"out"}),
            json!({"output_root":"/tmp"}),
            json!({"root":"/"}),
            json!({"max_bytes":999}),
            json!({"accept_stored_content":true}),
            json!({"target":""}),
            json!({"target":"x".repeat(129)}),
            json!({"target":"a\nb"}),
            json!({"input":"../escape"}),
        ] {
            let mut args = json!({"input":"missing","format":"text","target":"md"});
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let value = client.call("fileforge_plan", args).await;
            assert_eq!(value["error"]["code"], -32602, "{value}");
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        client.finish().await;
    });
}

#[test]
fn plan_input_encoding_formula_and_generated_budgets_fail_without_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let rectangular = (vec!["ordinary"; 250].join(",") + "\n").repeat(401);
        let cases: Vec<(&str, &str, Vec<u8>, u8)> = vec![
            ("text", "html", b"private-plan-marker\xff".to_vec(), 3),
            ("text", "md", b"private-plan-marker\0".to_vec(), 3),
            ("csv", "md", b"private-plan-marker,=1+1\n".to_vec(), 3),
            ("tsv", "md", b"private-plan-marker\t-1\n".to_vec(), 3),
            (
                "csv",
                "html",
                b"private-plan-marker,\"unfinished".to_vec(),
                2,
            ),
            ("text", "html", vec![b'&'; 3_400_000], 4),
            ("csv", "md", rectangular.into_bytes(), 4),
            ("text", "md", vec![b'x'; 4 * 1024 * 1024 + 1], 4),
            ("csv", "html", vec![b'x'; 4 * 1024 * 1024 + 1], 4),
            ("tsv", "html", vec![b'x'; delimited::MAX_FIELD_BYTES + 1], 4),
        ];
        for (format, target, source, code) in cases {
            std::fs::write(root.path().join("sample"), &source).unwrap();
            let value = client
                .call(
                    "fileforge_plan",
                    json!({"input":"sample","format":format,"target":target}),
                )
                .await;
            assert_eq!(value["result"]["isError"], true, "{value}");
            assert_eq!(
                value["result"]["structuredContent"]["exit_code"], code,
                "{value}"
            );
            assert_plan_metadata_only(&value);
            assert_eq!(std::fs::read(root.path().join("sample")).unwrap(), source);
            assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        }
        client.finish().await;
        std::fs::write(root.path().join("sample"), "private-plan-marker").unwrap();
        let mut client = Client::new(Server::new(root.path(), 1).unwrap());
        client.initialize().await;
        let caps = client.call("fileforge_capabilities", json!({})).await;
        assert_eq!(
            caps["result"]["structuredContent"]["planning_limits"]["max_input_bytes"],
            1
        );
        for format in ["text", "csv", "tsv"] {
            for target in ["html", "md"] {
                let value = client
                    .call(
                        "fileforge_plan",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(value["result"]["structuredContent"]["exit_code"], 4);
                assert_plan_metadata_only(&value);
            }
        }
        client.finish().await;
    });
}

#[test]
fn plan_all_explicit_routes_share_busy_and_running_cancellation() {
    for format in ["text", "csv", "tsv"] {
        for target in admitted_targets(format) {
            run(async {
                let root = tempfile::tempdir().unwrap();
                std::fs::write(root.path().join("sample"), "private-plan-marker").unwrap();
                let mut server = server(root.path());
                let (release, rx) = std::sync::mpsc::channel();
                let gate = Arc::new(TestGate {
                    started: tokio::sync::Notify::new(),
                    release: std::sync::Mutex::new(rx),
                });
                server.gate = Some(gate.clone());
                let worker = server.worker.clone();
                let mut client = Client::new(server);
                client.initialize().await;
                client.send(json!({"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"fileforge_plan","arguments":{"input":"sample","format":format,"target":target}}})).await;
                tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
                    .await
                    .unwrap();
                client.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":50}})).await;
                let busy = client
                    .call(
                        "fileforge_plan",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(busy["result"]["structuredContent"]["code"], "busy");
                assert_eq!(worker.available_permits(), 0);
                let caps = client.call("fileforge_capabilities", json!({})).await;
                assert_eq!(caps["result"]["isError"], false);
                release.send(()).unwrap();
                tokio::time::timeout(Duration::from_secs(3), async {
                    while worker.available_permits() == 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                client
                    .send(json!({"jsonrpc":"2.0","id":51,"method":"ping"}))
                    .await;
                assert_eq!(client.response().await["id"], 51);
                client.finish().await;
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
                assert_eq!(
                    std::fs::read_to_string(root.path().join("sample")).unwrap(),
                    "private-plan-marker"
                );
            });
        }
    }
}

#[cfg(unix)]
#[test]
fn plan_explicit_routes_keep_symlink_rejection() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "private-plan-marker").unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), root.path().join("sample"))
            .unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for format in ["text", "csv", "tsv"] {
            for target in admitted_targets(format) {
                let value = client
                    .call(
                        "fileforge_plan",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(value["result"]["structuredContent"]["exit_code"], 4);
                assert_plan_metadata_only(&value);
            }
        }
        client.finish().await;
    });
}

fn assert_conversion_failure(value: &Value) {
    assert_eq!(value["result"]["isError"], true, "{value}");
    let report = &value["result"]["structuredContent"];
    assert!(report["conversion"].is_null());
    assert!(report.get("html").is_none());
    assert!(report.get("publication").is_none());
    assert!(!value.to_string().contains("private-convert-marker"));
    assert!(!value.to_string().contains("private&#45;convert&#45;marker"));
    assert_eq!(
        serde_json::from_str::<Value>(value["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap(),
        *report
    );
    if report["code"] == "report_limit" {
        assert_eq!(
            report,
            &json!({
                "status":"error",
                "code":"report_limit",
                "message":"Report exceeds the MCP subset output budget; no output was emitted"
            })
        );
    }
}

#[test]
fn convert_six_routes_match_core_content_reports_and_preserve_inputs() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (format, source) in [
            (
                "text",
                "\u{feff}private-convert-marker 雪😀\r\n<script>```\n",
            ),
            ("csv", "\u{feff}private-convert-marker,雪😀\r\nshort\n"),
            ("tsv", "\u{feff}private-convert-marker\t雪😀\r\nshort\n"),
        ] {
            for source in [source, ""] {
                std::fs::write(root.path().join("sample"), source).unwrap();
                for target in ["html", "md"] {
                    let value = client
                        .call(
                            "fileforge_convert",
                            json!({"input":"sample","format":format,"target":target}),
                        )
                        .await;
                    assert_eq!(value["result"]["isError"], false, "{value}");
                    let (expected_report, expected_content, expected_metadata) =
                        match (format, target) {
                            ("text", _) => {
                                let r = plain_text::convert(
                                    &policy,
                                    Path::new("sample"),
                                    if target == "html" {
                                        plain_text::Target::Html
                                    } else {
                                        plain_text::Target::Md
                                    },
                                );
                                let c = r.conversion.unwrap();
                                let metadata = serde_json::to_value(&c).unwrap();
                                (r.report, c.content, Some(metadata))
                            }
                            (_, "html") => {
                                let (r, c) = html::convert(
                                    &policy,
                                    Path::new("sample"),
                                    if format == "csv" {
                                        delimited::Delimiter::Csv
                                    } else {
                                        delimited::Delimiter::Tsv
                                    },
                                );
                                (r, c.unwrap(), None)
                            }
                            _ => {
                                let r = delimited_markdown::convert(
                                    &policy,
                                    Path::new("sample"),
                                    if format == "csv" {
                                        delimited::Delimiter::Csv
                                    } else {
                                        delimited::Delimiter::Tsv
                                    },
                                    delimited_markdown::ValuePolicy::RejectFormulaLike,
                                );
                                let c = r.conversion.unwrap();
                                let metadata = serde_json::to_value(&c).unwrap();
                                (r.report, c.content, Some(metadata))
                            }
                        };
                    let report = &value["result"]["structuredContent"];
                    assert_eq!(report["conversion"]["content"], expected_content);
                    assert_eq!(report["conversion"]["format"], target);
                    assert_eq!(report["conversion"]["encoding"], "utf-8");
                    if let Some(metadata) = expected_metadata {
                        assert_eq!(report["conversion"], metadata);
                    }
                    let expected = serde_json::to_value(expected_report).unwrap();
                    for key in [
                        "status",
                        "exit_code",
                        "engine",
                        "fidelity",
                        "warnings",
                        "losses",
                        "diagnostics",
                        "input",
                        "requested_target",
                    ] {
                        assert_eq!(report[key], expected[key], "{format}/{target}/{key}");
                    }
                    assert_eq!(report["outputs"], json!([]));
                    assert!(report.get("publication").is_none());
                    assert!(report.get("output_sha256").is_none());
                    assert_eq!(
                        serde_json::from_str::<Value>(
                            value["result"]["content"][0]["text"].as_str().unwrap()
                        )
                        .unwrap(),
                        *report
                    );
                    assert!(serde_json::to_vec(report).unwrap().len() <= MAX_REPORT_BYTES);
                    assert!(serde_json::to_vec(&value).unwrap().len() < MAX_RESPONSE_BYTES);
                    // Content is disclosed only by explicit convert; plan stays metadata-only.
                    let plan = client
                        .call(
                            "fileforge_plan",
                            json!({"input":"sample","format":format,"target":target}),
                        )
                        .await;
                    assert!(plan["result"]["structuredContent"]
                        .get("conversion")
                        .is_none());
                    assert!(!plan.to_string().contains("private-convert-marker"));
                }
                assert_eq!(
                    std::fs::read_to_string(root.path().join("sample")).unwrap(),
                    source
                );
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
            }
        }
        client.finish().await;
    });
}

#[test]
fn convert_schema_capabilities_keep_existing_tools_and_limits() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        client
            .send(json!({"jsonrpc":"2.0","id":200,"method":"tools/list"}))
            .await;
        let listed = client.response().await;
        let tools = listed["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 10);
        for name in [
            "fileforge_capabilities",
            "fileforge_inspect",
            "fileforge_plan",
            "fileforge_extract",
            "fileforge_read_text",
            "fileforge_search_text",
            "fileforge_convert",
        ] {
            assert_eq!(tools.iter().filter(|t| t["name"] == name).count(), 1);
        }
        let tool = tools
            .iter()
            .find(|t| t["name"] == "fileforge_convert")
            .unwrap();
        let schema = &tool["inputSchema"];
        assert_eq!(schema["required"], json!(["input", "format", "target"]));
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"].as_object().unwrap().len(), 3);
        assert_eq!(
            schema["properties"]["format"]["enum"],
            json!(["text", "csv", "tsv"])
        );
        assert_eq!(
            schema["properties"]["target"]["enum"],
            json!(["html", "md", "csv", "tsv"])
        );
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
        let caps = client.call("fileforge_capabilities", json!({})).await;
        let caps = &caps["result"]["structuredContent"];
        assert_eq!(caps["conversion"], true);
        assert_eq!(caps["conversion_output"], true);
        assert_eq!(caps["publication"], false);
        assert_eq!(caps["conversion_formats"], json!(["text", "csv", "tsv"]));
        assert_eq!(
            caps["conversion_targets"],
            json!(["html", "md", "csv", "tsv"])
        );
        assert_eq!(caps["conversion_limits"], caps["planning_limits"]);
        assert_eq!(caps["max_report_bytes"], MAX_REPORT_BYTES);
        assert_eq!(caps["max_response_bytes"], MAX_RESPONSE_BYTES);
        assert_eq!(caps["max_frame_bytes"], MAX_FRAME_BYTES);
        assert_eq!(caps["max_session_messages"], MAX_SESSION_MESSAGES);
        assert_eq!(caps["max_active_file_operations"], 1);
        assert!(caps["conversion_content"]
            .as_str()
            .unwrap()
            .contains("untrusted inert data"));
        client.finish().await;
    });
}

#[test]
fn convert_rejects_missing_null_unknown_routes_and_policy_overrides_before_access() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let valid = json!({"input":"missing","format":"text","target":"html"});
        let mut cases = Vec::new();
        for field in ["input", "format", "target"] {
            let mut omitted = valid.clone();
            omitted.as_object_mut().unwrap().remove(field);
            cases.push(omitted);
            let mut null = valid.clone();
            null[field] = Value::Null;
            cases.push(null);
        }
        for format in ["docx", "xlsx", "pptx", "pdf", "auto", "TEXT", ""] {
            let mut v = valid.clone();
            v["format"] = json!(format);
            cases.push(v);
        }
        for target in ["text", "csv", "tsv", "xlsx", "pdf", "HTML", ""] {
            let mut v = valid.clone();
            v["target"] = json!(target);
            cases.push(v);
        }
        for (field, value) in [
            ("root", json!("/")),
            ("output", json!("out")),
            ("output_root", json!(".")),
            ("max_bytes", json!(1)),
            ("max_report_bytes", json!(1000000)),
            ("value_policy", json!("preserve")),
            ("accept_stored_content", json!(true)),
            ("offset", json!(0)),
            ("length", json!(10)),
        ] {
            let mut v = valid.clone();
            v[field] = value;
            cases.push(v);
        }
        for input in [
            "../outside",
            "/absolute",
            "https://example.invalid/x",
            "a\\b",
            "",
        ] {
            let mut v = valid.clone();
            v["input"] = json!(input);
            cases.push(v);
        }
        for args in cases {
            let value = client.call("fileforge_convert", args).await;
            assert_eq!(value["error"]["code"], -32602, "{value}");
            assert!(value.get("result").is_none());
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        client.finish().await;
    });
}

#[test]
fn convert_serialized_and_generated_budgets_fail_without_partial_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        // All six small results must fit; a refusal is never accepted here.
        std::fs::write(root.path().join("sample"), "ordinary text").unwrap();
        for format in ["text", "csv", "tsv"] {
            for target in ["html", "md"] {
                let result = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(result["result"]["isError"], false, "{result}");
                assert!(
                    serde_json::to_vec(&result["result"]["structuredContent"])
                        .unwrap()
                        .len()
                        <= MAX_REPORT_BYTES
                );
            }
        }
        for format in ["text", "csv", "tsv"] {
            let content = if format == "text" {
                format!("private-convert-marker{}", "\\".repeat(80_000))
            } else {
                format!("private-convert-marker\n{}", "\\\\\n".repeat(9000))
            };
            std::fs::write(root.path().join("sample"), content).unwrap();
            for target in ["html", "md"] {
                let value = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_conversion_failure(&value);
                assert_eq!(
                    value["result"]["structuredContent"]["code"], "report_limit",
                    "{format}/{target}: {value}"
                );
            }
        }
        std::fs::write(
            root.path().join("sample"),
            format!("private-convert-marker{}", "&".repeat(3_400_000)),
        )
        .unwrap();
        let value = client
            .call(
                "fileforge_convert",
                json!({"input":"sample","format":"text","target":"html"}),
            )
            .await;
        assert_conversion_failure(&value);
        assert!(value["result"]["structuredContent"]["diagnostics"]
            .as_array()
            .is_some_and(|v| !v.is_empty()));
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        client.finish().await;
    });
}

#[test]
fn convert_input_encoding_formula_and_launch_limits_preserve_failure_contracts() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for format in ["text", "csv", "tsv"] {
            for bytes in [
                b"private-convert-marker\xff".to_vec(),
                vec![b'x'; 4 * 1024 * 1024 + 1],
            ] {
                std::fs::write(root.path().join("sample"), bytes).unwrap();
                for target in ["html", "md"] {
                    let value = client
                        .call(
                            "fileforge_convert",
                            json!({"input":"sample","format":format,"target":target}),
                        )
                        .await;
                    assert_conversion_failure(&value);
                }
            }
        }
        for format in ["csv", "tsv"] {
            for source in ["=1+1", "-12", "@cmd"] {
                std::fs::write(root.path().join("sample"), source).unwrap();
                let value = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":"md"}),
                    )
                    .await;
                assert_conversion_failure(&value);
                // HTML keeps the established inert-text contract, without formula evaluation.
                let value = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":"html"}),
                    )
                    .await;
                assert_eq!(value["result"]["isError"], false);
            }
        }
        client.finish().await;
        std::fs::write(root.path().join("sample"), "private-convert-marker").unwrap();
        let mut client = Client::new(Server::new(root.path(), 3).unwrap());
        client.initialize().await;
        for format in ["text", "csv", "tsv"] {
            for target in ["html", "md"] {
                let value = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_conversion_failure(&value);
            }
        }
        client.finish().await;
    });
}

#[cfg(unix)]
#[test]
fn convert_all_routes_reject_symlink_without_disclosing_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "private-convert-marker").unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), root.path().join("sample"))
            .unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for format in ["text", "csv", "tsv"] {
            for target in admitted_targets(format) {
                let value = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_conversion_failure(&value);
            }
        }
        client.finish().await;
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    });
}

#[test]
fn convert_all_explicit_routes_share_busy_and_running_cancellation() {
    for format in ["text", "csv", "tsv"] {
        for target in admitted_targets(format) {
            run(async {
                let root = tempfile::tempdir().unwrap();
                std::fs::write(root.path().join("sample"), "private-convert-marker").unwrap();
                let mut server = server(root.path());
                let (release, rx) = std::sync::mpsc::channel();
                let gate = Arc::new(TestGate {
                    started: tokio::sync::Notify::new(),
                    release: std::sync::Mutex::new(rx),
                });
                server.gate = Some(gate.clone());
                let worker = server.worker.clone();
                let mut client = Client::new(server);
                client.initialize().await;
                client.send(json!({"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"fileforge_convert","arguments":{"input":"sample","format":format,"target":target}}})).await;
                tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
                    .await
                    .unwrap();
                client.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":50}})).await;
                let busy = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(busy["result"]["structuredContent"]["code"], "busy");
                assert_eq!(worker.available_permits(), 0);
                let caps = client.call("fileforge_capabilities", json!({})).await;
                assert_eq!(caps["result"]["isError"], false);
                release.send(()).unwrap();
                tokio::time::timeout(Duration::from_secs(3), async {
                    while worker.available_permits() == 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                client
                    .send(json!({"jsonrpc":"2.0","id":51,"method":"ping"}))
                    .await;
                assert_eq!(client.response().await["id"], 51);
                client.finish().await;
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
                assert_eq!(
                    std::fs::read_to_string(root.path().join("sample")).unwrap(),
                    "private-convert-marker"
                );
            });
        }
    }
}

#[test]
fn convert_report_boundary_is_inclusive_and_never_returns_a_prefix() {
    let empty = json!({"conversion":{"content":""}});
    let overhead = serde_json::to_vec(&empty).unwrap().len();
    let marker = "private-convert-marker";
    let mut content = format!(
        "{marker}{}",
        "x".repeat(MAX_REPORT_BYTES - overhead - marker.len())
    );
    let exact = json!({"conversion":{"content":content}});
    assert_eq!(serde_json::to_vec(&exact).unwrap().len(), MAX_REPORT_BYTES);
    let CallToolResponse::Complete(response) = bounded_report(&exact, false) else {
        panic!("expected complete response")
    };
    let value = serde_json::to_value(response).unwrap();
    assert_eq!(value["isError"], false);
    assert_eq!(value["structuredContent"], exact);
    assert_eq!(
        serde_json::from_str::<Value>(value["content"][0]["text"].as_str().unwrap()).unwrap(),
        exact
    );
    assert!(serde_json::to_vec(&value).unwrap().len() < MAX_RESPONSE_BYTES);
    content.push('x');
    let oversized = json!({"conversion":{"content":content}});
    assert_eq!(
        serde_json::to_vec(&oversized).unwrap().len(),
        MAX_REPORT_BYTES + 1
    );
    let CallToolResponse::Complete(response) = bounded_report(&oversized, false) else {
        panic!("expected complete response")
    };
    let value = json!({"result":serde_json::to_value(response).unwrap()});
    assert_conversion_failure(&value);
    assert_eq!(value["result"]["structuredContent"]["code"], "report_limit");
}

fn admitted_targets(format: &str) -> Vec<&'static str> {
    if format == "text" {
        vec!["html", "md"]
    } else {
        vec!["html", "md", "csv", "tsv"]
    }
}
fn verify_route(format: &str, target: &str) -> fileforge_core::verify::Route {
    use fileforge_core::verify::Route;
    if format == "text" {
        Route::PlainText {
            target: if target == "html" {
                plain_text::Target::Html
            } else {
                plain_text::Target::Md
            },
        }
    } else {
        let format = if format == "csv" {
            delimited::Delimiter::Csv
        } else {
            delimited::Delimiter::Tsv
        };
        if target == "html" {
            Route::DelimitedHtml { format }
        } else if matches!(target, "csv" | "tsv") {
            Route::Delimited {
                format,
                target: if target == "csv" {
                    delimited::Delimiter::Csv
                } else {
                    delimited::Delimiter::Tsv
                },
                value_policy: delimited_table::ValuePolicy::RejectFormulaLike,
            }
        } else {
            Route::DelimitedMarkdown {
                format,
                value_policy: delimited_markdown::ValuePolicy::RejectFormulaLike,
            }
        }
    }
}
fn verification_artifact(policy: &Policy, format: &str, target: &str) -> String {
    if format == "text" {
        plain_text::convert(
            policy,
            Path::new("sample"),
            if target == "html" {
                plain_text::Target::Html
            } else {
                plain_text::Target::Md
            },
        )
        .conversion
        .unwrap()
        .content
    } else {
        let source = if format == "csv" {
            delimited::Delimiter::Csv
        } else {
            delimited::Delimiter::Tsv
        };
        if target == "html" {
            html::convert(policy, Path::new("sample"), source)
                .1
                .unwrap()
        } else if matches!(target, "csv" | "tsv") {
            delimited_table::convert(
                policy,
                Path::new("sample"),
                source,
                if target == "csv" {
                    delimited::Delimiter::Csv
                } else {
                    delimited::Delimiter::Tsv
                },
                delimited_table::ValuePolicy::RejectFormulaLike,
            )
            .conversion
            .unwrap()
            .content
        } else {
            delimited_markdown::convert(
                policy,
                Path::new("sample"),
                source,
                delimited_markdown::ValuePolicy::RejectFormulaLike,
            )
            .conversion
            .unwrap()
            .content
        }
    }
}
fn assert_verification_metadata_only(value: &Value) {
    let report = &value["result"]["structuredContent"];
    for key in [
        "conversion",
        "content",
        "html",
        "markdown",
        "text",
        "document",
        "publication",
    ] {
        assert!(report.get(key).is_none(), "unexpected {key}");
    }
    assert_eq!(report["outputs"], json!([]));
    assert!(!value.to_string().contains("private-verify-marker"));
    assert!(!value.to_string().contains("private&#45;verify&#45;marker"));
    assert_eq!(
        serde_json::from_str::<Value>(value["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap(),
        *report
    );
    assert!(serde_json::to_vec(report).unwrap().len() <= MAX_REPORT_BYTES);
}
fn assert_verification_error(value: &Value) {
    assert_eq!(value["result"]["isError"], true, "{value}");
    assert_verification_metadata_only(value);
    let report = &value["result"]["structuredContent"];
    assert_eq!(report["status"], "failed");
    assert_ne!(report["exit_code"], 0);
    assert_ne!(report["exit_code"], 6);
    assert!(report["verification"].is_null());
}

#[test]
fn verify_ten_routes_match_core_for_equal_different_and_empty_sources_without_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (format, source) in [
            (
                "text",
                "\u{feff}private-verify-marker 雪😀\r\n<script>```\n",
            ),
            ("csv", "\u{feff}private-verify-marker,雪😀\r\nshort\n"),
            ("tsv", "\u{feff}private-verify-marker\t雪😀\r\nshort\n"),
        ] {
            for source in [source, ""] {
                std::fs::write(root.path().join("sample"), source).unwrap();
                for target in admitted_targets(format) {
                    let expected_bytes = verification_artifact(&policy, format, target);
                    for matches in [true, false] {
                        let actual = if matches {
                            expected_bytes.clone()
                        } else {
                            format!("{expected_bytes}different")
                        };
                        std::fs::write(root.path().join("artifact"), &actual).unwrap();
                        let response=client.call("fileforge_verify",json!({"input":"sample","against":"artifact","format":format,"target":target})).await;
                        assert_verification_metadata_only(&response);
                        assert_eq!(response["result"]["isError"], !matches);
                        let report = &response["result"]["structuredContent"];
                        assert_eq!(
                            report["status"],
                            if matches { "success" } else { "mismatch" }
                        );
                        assert_eq!(report["exit_code"], if matches { 0 } else { 6 });
                        assert_eq!(report["against"], "artifact");
                        let comparison = &report["verification"];
                        assert_eq!(comparison["matches"], matches);
                        assert_eq!(comparison["expected_bytes"], expected_bytes.len());
                        assert_eq!(comparison["actual_bytes"], actual.len());
                        assert_eq!(
                            comparison["expected_sha256"],
                            fileforge_core::sha256_bytes(expected_bytes.as_bytes())
                        );
                        assert_eq!(
                            comparison["actual_sha256"],
                            fileforge_core::sha256_bytes(actual.as_bytes())
                        );
                        let expected = fileforge_core::verify::verify(
                            &policy,
                            Path::new("sample"),
                            Path::new("artifact"),
                            &verify_route(format, target),
                        );
                        let expected = serde_json::to_value(expected).unwrap();
                        for key in [
                            "status",
                            "exit_code",
                            "engine",
                            "fidelity",
                            "warnings",
                            "losses",
                            "diagnostics",
                            "input",
                            "requested_target",
                            "against",
                            "verification",
                        ] {
                            assert_eq!(report[key], expected[key], "{format}/{target}/{key}");
                        }
                        if !matches {
                            assert!(report["diagnostics"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|d| d["code"] == "verification_mismatch"));
                        }
                        assert_eq!(
                            std::fs::read(root.path().join("sample")).unwrap(),
                            source.as_bytes()
                        );
                        assert_eq!(
                            std::fs::read(root.path().join("artifact")).unwrap(),
                            actual.as_bytes()
                        );
                        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
                    }
                }
            }
        }
        client.finish().await;
    });
}

#[test]
fn verify_schema_capabilities_preserve_existing_interfaces_and_per_file_budgets() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(Server::new(root.path(), 64).unwrap());
        client.initialize().await;
        client
            .send(json!({"jsonrpc":"2.0","id":200,"method":"tools/list"}))
            .await;
        let list = client.response().await;
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 10);
        for name in [
            "fileforge_capabilities",
            "fileforge_inspect",
            "fileforge_plan",
            "fileforge_extract",
            "fileforge_read_text",
            "fileforge_search_text",
            "fileforge_convert",
            "fileforge_verify",
        ] {
            assert_eq!(tools.iter().filter(|t| t["name"] == name).count(), 1);
        }
        let tool = tools
            .iter()
            .find(|t| t["name"] == "fileforge_verify")
            .unwrap();
        let schema = &tool["inputSchema"];
        assert_eq!(
            schema["required"],
            json!(["input", "against", "format", "target"])
        );
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"].as_object().unwrap().len(), 4);
        assert_eq!(
            schema["properties"]["input"],
            schema["properties"]["against"]
        );
        assert_eq!(
            schema["properties"]["format"]["enum"],
            json!(["text", "csv", "tsv"])
        );
        assert_eq!(
            schema["properties"]["target"]["enum"],
            json!(["html", "md", "csv", "tsv"])
        );
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
        let caps = client.call("fileforge_capabilities", json!({})).await;
        let caps = &caps["result"]["structuredContent"];
        assert_eq!(caps["verification"], true);
        assert_eq!(caps["conversion"], true);
        assert_eq!(caps["publication"], false);
        assert_eq!(caps["verification_formats"], json!(["text", "csv", "tsv"]));
        assert_eq!(
            caps["verification_targets"],
            json!(["html", "md", "csv", "tsv"])
        );
        assert_eq!(
            caps["verification_limits"],
            json!({"max_source_bytes":64,"max_artifact_bytes":64,"max_generated_bytes":plain_text::MAX_OUTPUT_BYTES,"max_report_bytes":MAX_REPORT_BYTES,
                "max_rows":delimited::MAX_ROWS,"max_columns":delimited::MAX_COLUMNS,
                "max_field_bytes":delimited::MAX_FIELD_BYTES,
                "markdown_max_rectangular_cells":delimited_markdown::MAX_RECTANGULAR_CELLS})
        );
        assert_eq!(caps["max_active_file_operations"], 1);
        assert_eq!(caps["max_report_bytes"], MAX_REPORT_BYTES);
        assert_eq!(caps["max_response_bytes"], MAX_RESPONSE_BYTES);
        assert_eq!(caps["max_frame_bytes"], MAX_FRAME_BYTES);
        assert_eq!(caps["max_session_messages"], MAX_SESSION_MESSAGES);
        client.finish().await;
    });
}

#[test]
fn verify_arguments_and_both_paths_reject_overrides_before_file_access() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let valid = json!({"input":"missing","against":"artifact","format":"text","target":"md"});
        let mut cases = Vec::new();
        for key in ["input", "against", "format", "target"] {
            let mut args = valid.clone();
            args.as_object_mut().unwrap().remove(key);
            cases.push(args);
            let mut args = valid.clone();
            args[key] = Value::Null;
            cases.push(args);
        }
        for key in ["input", "against"] {
            for path in [
                "../outside",
                "/absolute",
                "a\\b",
                "https://example.invalid/file",
                "",
                "C:stream",
            ] {
                let mut args = valid.clone();
                args[key] = json!(path);
                cases.push(args);
            }
        }
        for format in ["pdf", "docx", "xlsx", "pptx", "auto", "TEXT"] {
            let mut args = valid.clone();
            args["format"] = json!(format);
            cases.push(args);
        }
        for target in ["text", "csv", "tsv", "xlsx", "pdf", "MD"] {
            let mut args = valid.clone();
            args["target"] = json!(target);
            cases.push(args);
        }
        for (key, value) in [
            ("root", json!("/")),
            ("output", json!("new")),
            ("output_root", json!(".")),
            ("max_bytes", json!(1000)),
            ("max_artifact_bytes", json!(1000)),
            ("max_report_bytes", json!(1000)),
            ("value_policy", json!("preserve")),
            ("accept_stored_content", json!(true)),
            ("format_guess", json!(true)),
        ] {
            let mut args = valid.clone();
            args[key] = value;
            cases.push(args);
        }
        for args in cases {
            let response = client.call("fileforge_verify", args).await;
            assert_eq!(response["error"]["code"], -32602, "{response}");
            assert!(response.get("result").is_none());
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        client.finish().await;
    });
}

#[test]
fn verify_missing_invalid_sources_and_formula_failures_return_no_evidence() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
        for format in ["text", "csv", "tsv"] {
            for target in ["html", "md"] {
                std::fs::write(root.path().join("sample"), "private-verify-marker").unwrap();
                let response=client.call("fileforge_verify",json!({"input":"sample","against":"missing","format":format,"target":target})).await;
                assert_verification_error(&response);
                std::fs::write(root.path().join("artifact"), "private-verify-marker").unwrap();
                let response=client.call("fileforge_verify",json!({"input":"missing","against":"artifact","format":format,"target":target})).await;
                assert_verification_error(&response);
                std::fs::write(root.path().join("sample"), b"private-verify-marker\xff").unwrap();
                let response=client.call("fileforge_verify",json!({"input":"sample","against":"artifact","format":format,"target":target})).await;
                assert_verification_error(&response);
                let expected = fileforge_core::verify::verify(
                    &policy,
                    Path::new("sample"),
                    Path::new("artifact"),
                    &verify_route(format, target),
                );
                assert_eq!(
                    response["result"]["structuredContent"]["exit_code"],
                    expected.report.exit_code
                );
                assert_eq!(
                    response["result"]["structuredContent"]["diagnostics"],
                    serde_json::to_value(expected.report.diagnostics).unwrap()
                );
            }
        }
        for format in ["csv", "tsv"] {
            std::fs::write(root.path().join("sample"), "=1+1").unwrap();
            let response = client
                .call(
                    "fileforge_verify",
                    json!({"input":"sample","against":"artifact","format":format,"target":"md"}),
                )
                .await;
            assert_verification_error(&response);
            let artifact = verification_artifact(&policy, format, "html");
            std::fs::write(root.path().join("artifact"), artifact).unwrap();
            let response = client
                .call(
                    "fileforge_verify",
                    json!({"input":"sample","against":"artifact","format":format,"target":"html"}),
                )
                .await;
            assert_eq!(response["result"]["isError"], false);
            assert_eq!(
                response["result"]["structuredContent"]["verification"]["matches"],
                true
            );
        }
        client.finish().await;
    });
}

#[test]
fn verify_source_generated_and_artifact_limits_never_return_partial_evidence() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        std::fs::write(root.path().join("artifact"), "").unwrap();
        std::fs::write(root.path().join("sample"), vec![b'x'; 4 * 1024 * 1024 + 1]).unwrap();
        for format in ["text", "csv", "tsv"] {
            for target in ["html", "md"] {
                let response=client.call("fileforge_verify",json!({"input":"sample","against":"artifact","format":format,"target":target})).await;
                assert_verification_error(&response);
            }
        }
        std::fs::write(root.path().join("sample"), "&".repeat(3_400_000)).unwrap();
        let response = client
            .call(
                "fileforge_verify",
                json!({"input":"sample","against":"artifact","format":"text","target":"html"}),
            )
            .await;
        assert_verification_error(&response);
        std::fs::write(root.path().join("sample"), "ordinary").unwrap();
        std::fs::File::create(root.path().join("artifact"))
            .unwrap()
            .set_len(fileforge_core::verify::MAX_ARTIFACT_BYTES + 1)
            .unwrap();
        for format in ["text", "csv", "tsv"] {
            for target in ["html", "md"] {
                let response=client.call("fileforge_verify",json!({"input":"sample","against":"artifact","format":format,"target":target})).await;
                assert_verification_error(&response);
            }
        }
        client.finish().await;
        let mut client = Client::new(Server::new(root.path(), 64).unwrap());
        client.initialize().await;
        // Exactly the lower launch cap can produce a mismatch, not an input error.
        for size in [64, 65] {
            std::fs::write(root.path().join("artifact"), vec![b'x'; size]).unwrap();
            for format in ["text", "csv", "tsv"] {
                for target in ["html", "md"] {
                    let response=client.call("fileforge_verify",json!({"input":"sample","against":"artifact","format":format,"target":target})).await;
                    if size == 64 {
                        assert_verification_metadata_only(&response);
                        assert_eq!(response["result"]["structuredContent"]["exit_code"], 6);
                        assert_eq!(
                            response["result"]["structuredContent"]["verification"]["actual_bytes"],
                            64
                        );
                    } else {
                        assert_verification_error(&response);
                    }
                }
            }
        }
        std::fs::write(root.path().join("artifact"), "").unwrap();
        std::fs::write(root.path().join("sample"), "x".repeat(65)).unwrap();
        let response = client
            .call(
                "fileforge_verify",
                json!({"input":"sample","against":"artifact","format":"text","target":"md"}),
            )
            .await;
        assert_verification_error(&response);
        client.finish().await;
    });
}

#[test]
fn verify_source_artifact_identity_aliases_are_rejected_for_all_routes() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("sample"), "private-verify-marker").unwrap();
        std::fs::hard_link(root.path().join("sample"), root.path().join("alias")).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for against in ["sample", "alias"] {
            for format in ["text", "csv", "tsv"] {
                for target in admitted_targets(format) {
                    let response=client.call("fileforge_verify",json!({"input":"sample","against":against,"format":format,"target":target})).await;
                    assert_verification_error(&response);
                    assert_eq!(response["result"]["structuredContent"]["exit_code"], 4);
                }
            }
        }
        assert_eq!(
            std::fs::read_to_string(root.path().join("sample")).unwrap(),
            "private-verify-marker"
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
        client.finish().await;
    });
}

#[cfg(unix)]
#[test]
fn verify_both_input_paths_reject_symlinks_without_disclosure() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "private-verify-marker").unwrap();
        std::fs::write(root.path().join("sample"), "ordinary").unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), root.path().join("link"))
            .unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (input, against) in [("sample", "link"), ("link", "sample")] {
            for format in ["text", "csv", "tsv"] {
                for target in admitted_targets(format) {
                    let response=client.call("fileforge_verify",json!({"input":input,"against":against,"format":format,"target":target})).await;
                    assert_verification_error(&response);
                }
            }
        }
        client.finish().await;
    });
}

#[test]
fn verify_all_explicit_routes_share_busy_and_running_cancellation() {
    for format in ["text", "csv", "tsv"] {
        for target in admitted_targets(format) {
            run(async {
                let root = tempfile::tempdir().unwrap();
                std::fs::write(root.path().join("sample"), "private-verify-marker").unwrap();
                let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
                let artifact = verification_artifact(&policy, format, target);
                std::fs::write(root.path().join("artifact"), &artifact).unwrap();
                let mut server = server(root.path());
                let (release, rx) = std::sync::mpsc::channel();
                let gate = Arc::new(TestGate {
                    started: tokio::sync::Notify::new(),
                    release: std::sync::Mutex::new(rx),
                });
                server.gate = Some(gate.clone());
                let worker = server.worker.clone();
                let mut client = Client::new(server);
                client.initialize().await;
                client.send(json!({"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"fileforge_verify","arguments":{"input":"sample","against":"artifact","format":format,"target":target}}})).await;
                tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
                    .await
                    .unwrap();
                client.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":50}})).await;
                let busy = client
                    .call(
                        "fileforge_verify",
                        json!({"input":"sample","against":"artifact","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(busy["result"]["structuredContent"]["code"], "busy");
                assert_eq!(worker.available_permits(), 0);
                let caps = client.call("fileforge_capabilities", json!({})).await;
                assert_eq!(caps["result"]["isError"], false);
                release.send(()).unwrap();
                tokio::time::timeout(Duration::from_secs(3), async {
                    while worker.available_permits() == 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                client
                    .send(json!({"jsonrpc":"2.0","id":51,"method":"ping"}))
                    .await;
                assert_eq!(client.response().await["id"], 51);
                client.finish().await;
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
                assert_eq!(
                    std::fs::read_to_string(root.path().join("artifact")).unwrap(),
                    artifact
                );
                assert_eq!(
                    std::fs::read_to_string(root.path().join("sample")).unwrap(),
                    "private-verify-marker"
                );
            });
        }
    }
}

#[test]
fn verify_large_artifacts_return_only_bounded_metadata_for_all_ten_routes() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for format in ["text", "csv", "tsv"] {
            let source = if format == "text" {
                format!("private-verify-marker{}", "a".repeat(200_000))
            } else {
                format!(
                    "private-verify-marker\n{}",
                    "ordinary-long-row\n".repeat(9000)
                )
            };
            std::fs::write(root.path().join("sample"), &source).unwrap();
            for target in admitted_targets(format) {
                let artifact = verification_artifact(&policy, format, target);
                assert!(artifact.len() > MAX_REPORT_BYTES);
                std::fs::write(root.path().join("artifact"), &artifact).unwrap();
                let response=client.call("fileforge_verify",json!({"input":"sample","against":"artifact","format":format,"target":target})).await;
                assert_verification_metadata_only(&response);
                assert_eq!(response["result"]["isError"], false);
                assert_eq!(
                    response["result"]["structuredContent"]["verification"]["matches"],
                    true
                );
                assert_eq!(
                    response["result"]["structuredContent"]["verification"]["actual_bytes"],
                    artifact.len()
                );
                assert_eq!(
                    std::fs::read_to_string(root.path().join("artifact")).unwrap(),
                    artifact
                );
                assert_eq!(
                    std::fs::read_to_string(root.path().join("sample")).unwrap(),
                    source
                );
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
            }
        }
        client.finish().await;
    });
}

#[test]
fn reencoding_plan_convert_match_core_and_keep_all_content_boundaries() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for (format, source_format, sep) in [
            ("csv", delimited::Delimiter::Csv, ','),
            ("tsv", delimited::Delimiter::Tsv, '\t'),
        ] {
            for source in [
                String::new(),
                format!("\u{feff}private-plan-marker{sep}雪😀\nshort\n"),
                format!("\"quote\"\"x\"{sep}\"embedded\nline\"\n{sep}\n"),
            ] {
                std::fs::write(root.path().join("sample"), &source).unwrap();
                for (target, target_format) in [
                    ("csv", delimited::Delimiter::Csv),
                    ("tsv", delimited::Delimiter::Tsv),
                ] {
                    let expected = delimited_table::convert(
                        &policy,
                        Path::new("sample"),
                        source_format,
                        target_format,
                        delimited_table::ValuePolicy::RejectFormulaLike,
                    );
                    let expected = serde_json::to_value(expected).unwrap();
                    let args = json!({"input":"sample","format":format,"target":target});
                    let plan = client.call("fileforge_plan", args.clone()).await;
                    assert_plan_metadata_only(&plan);
                    let converted = client.call("fileforge_convert", args).await;
                    assert_eq!(converted["result"]["isError"], false);
                    let actual = &converted["result"]["structuredContent"];
                    for key in [
                        "status",
                        "exit_code",
                        "input",
                        "engine",
                        "fidelity",
                        "warnings",
                        "losses",
                        "diagnostics",
                        "requested_target",
                        "conversion",
                    ] {
                        assert_eq!(actual[key], expected[key], "{format}/{target}/{key}");
                        if key != "conversion" {
                            assert_eq!(plan["result"]["structuredContent"][key], expected[key]);
                        }
                    }
                    assert_eq!(actual["outputs"], json!([]));
                    assert!(actual.get("publication").is_none());
                    assert!(actual.get("output_sha256").is_none());
                    assert_eq!(
                        serde_json::from_str::<Value>(
                            converted["result"]["content"][0]["text"].as_str().unwrap()
                        )
                        .unwrap(),
                        *actual
                    );
                    assert_eq!(
                        std::fs::read_to_string(root.path().join("sample")).unwrap(),
                        source
                    );
                    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
                }
            }
        }
        client.finish().await;
    });
}

#[test]
fn reencoding_errors_and_report_limits_fail_without_partial_content() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        for format in ["csv", "tsv"] {
            for (source, code) in [
                (b"=1+1".to_vec(), 3),
                (b"-12".to_vec(), 3),
                (vec![0xff], 3),
                (b"\"unfinished".to_vec(), 2),
                (vec![b'a'; 65537], 4),
                (b"a\n".repeat(10001), 4),
            ] {
                std::fs::write(root.path().join("sample"), &source).unwrap();
                std::fs::write(root.path().join("artifact"), "ordinary").unwrap();
                for target in ["csv", "tsv"] {
                    for tool in ["fileforge_plan", "fileforge_convert", "fileforge_verify"] {
                        let mut args = json!({"input":"sample","format":format,"target":target});
                        if tool == "fileforge_verify" {
                            args["against"] = json!("artifact");
                        }
                        let response = client.call(tool, args).await;
                        assert_eq!(response["result"]["isError"], true, "{response}");
                        let report = &response["result"]["structuredContent"];
                        assert_eq!(report["exit_code"], code);
                        assert_eq!(report["outputs"], json!([]));
                        assert!(report.get("conversion").is_none_or(Value::is_null));
                        if tool == "fileforge_verify" {
                            assert_verification_error(&response);
                        }
                    }
                }
            }
            // Artifact bytes fit 128 KiB, but JSON quote escaping alone exceeds it.
            let quoted = format!("\"{}\"\n", "\"\"".repeat(40_000));
            std::fs::write(root.path().join("sample"), quoted).unwrap();
            let policy = Policy::new(root.path(), DEFAULT_MAX_BYTES).unwrap();
            for target in ["csv", "tsv"] {
                assert!(verification_artifact(&policy, format, target).len() < MAX_REPORT_BYTES);
                let r = client
                    .call(
                        "fileforge_convert",
                        json!({"input":"sample","format":format,"target":target}),
                    )
                    .await;
                assert_eq!(r["result"]["structuredContent"]["code"], "report_limit");
                assert!(r["result"]["structuredContent"].get("conversion").is_none());
            }
            let source = "private-verify-marker\n".to_owned() + &"ordinary-long-row\n".repeat(9000);
            std::fs::write(root.path().join("sample"), &source).unwrap();
            for target in ["csv", "tsv"] {
                let args = json!({"input":"sample","format":format,"target":target});
                let response = client.call("fileforge_convert", args.clone()).await;
                assert_eq!(
                    response["result"]["structuredContent"]["code"],
                    "report_limit"
                );
                assert!(!response.to_string().contains("private-verify-marker"));
                assert!(response["result"]["structuredContent"]
                    .get("conversion")
                    .is_none());
                let plan = client.call("fileforge_plan", args).await;
                assert_eq!(plan["result"]["isError"], false);
                assert!(!plan.to_string().contains("private-verify-marker"));
            }
        }
        client.finish().await;
    });
}

#[test]
fn reencoding_schema_routes_compatibility_and_early_rejection_are_explicit() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(server(root.path()));
        client.initialize().await;
        let caps = client.call("fileforge_capabilities", json!({})).await;
        let routes = json!({"text":["html","md"],"csv":["html","md","csv","tsv"],"tsv":["html","md","csv","tsv"]});
        for key in [
            "planning_routes",
            "conversion_routes",
            "verification_routes",
        ] {
            assert_eq!(caps["result"]["structuredContent"][key], routes);
        }
        for tool in tools()
            .into_iter()
            .filter(|t| matches!(t.name.as_ref(), "fileforge_convert" | "fileforge_verify"))
        {
            let schema = serde_json::to_value(tool.input_schema).unwrap();
            assert_eq!(
                schema["anyOf"],
                json!([{"properties":{"format":{"enum":["text"]},"target":{"enum":["html","md"]}}},{"properties":{"format":{"enum":["csv","tsv"]},"target":{"enum":["html","md","csv","tsv"]}}}])
            );
        }
        for target in ["csv", "tsv"] {
            for tool in ["fileforge_convert", "fileforge_verify"] {
                let mut args = json!({"input":"missing","format":"text","target":target});
                if tool == "fileforge_verify" {
                    args["against"] = json!("also-missing");
                }
                let r = client.call(tool, args).await;
                assert_eq!(r["error"]["code"], -32602);
                assert!(r.get("result").is_none());
            }
            std::fs::write(root.path().join("sample"), "ordinary").unwrap();
            for args in [
                json!({"input":"sample","target":target}),
                json!({"input":"sample","format":"text","target":target}),
            ] {
                let r = client.call("fileforge_plan", args).await;
                assert_eq!(r["result"]["structuredContent"]["status"], "unsupported");
            }
        }
        client.finish().await;
    });
}

#[test]
fn reencoding_launch_limits_and_preserve_override_remain_closed() {
    run(async {
        let root = tempfile::tempdir().unwrap();
        let mut client = Client::new(Server::new(root.path(), 64).unwrap());
        client.initialize().await;
        for format in ["csv", "tsv"] {
            for target in ["csv", "tsv"] {
                std::fs::write(root.path().join("sample"), "a".repeat(60)).unwrap();
                // Quoting plus CRLF produces an exact 64-byte artifact.
                std::fs::write(
                    root.path().join("artifact"),
                    format!("\"{}\"\r\n", "a".repeat(60)),
                )
                .unwrap();
                let args =
                    json!({"input":"sample","against":"artifact","format":format,"target":target});
                let r = client.call("fileforge_verify", args.clone()).await;
                assert_eq!(r["result"]["isError"], false);
                std::fs::write(root.path().join("artifact"), "a".repeat(65)).unwrap();
                let r = client.call("fileforge_verify", args).await;
                assert_verification_error(&r);
                assert_eq!(r["result"]["structuredContent"]["exit_code"], 4);
                std::fs::write(root.path().join("sample"), "a".repeat(65)).unwrap();
                for tool in ["fileforge_plan", "fileforge_convert", "fileforge_verify"] {
                    let mut args = json!({"input":"sample","format":format,"target":target});
                    if tool == "fileforge_verify" {
                        args["against"] = json!("artifact");
                    }
                    let r = client.call(tool, args.clone()).await;
                    assert_eq!(r["result"]["structuredContent"]["exit_code"], 4);
                    args["value_policy"] = json!("preserve");
                    let r = client.call(tool, args).await;
                    assert_eq!(r["error"]["code"], -32602);
                }
            }
        }
        client.finish().await;
    });
}

#[test]
fn reencoding_documentation_records_exact_routes_and_non_disclosure_limits() {
    let protocol = include_str!("../../../docs/mcp-stdio.md");
    let skill = include_str!("../../../skills/fileforge/SKILL.md");
    let examples = include_str!("../../../skills/fileforge/references/examples.md");
    for document in [protocol, skill, examples] {
        for required in [
            "planning_routes",
            "conversion_routes",
            "verification_routes",
            "128 KiB",
            "CSV/TSV → CSV/TSV",
        ] {
            assert!(document.contains(required), "missing {required}");
        }
        assert!(!document.contains("only these six text routes"));
    }
    assert!(protocol.contains("not a full Cartesian product"));
    assert!(
        protocol.contains("without content prefixes") || protocol.contains("no partial content")
    );
    assert!(protocol.contains("no MCP value-policy override"));
    assert!(include_str!("../../../docs/plan-plain-text.md").contains("same ten explicit routes"));
    assert!(include_str!("../../../README.md").contains("合计十条路线（不支持 text→CSV/TSV）"));
}
