use std::process::{Command, Output, Stdio};
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}
#[test]
fn mcp_requires_explicit_root_and_never_leaks_cli_json_to_protocol_stdout() {
    for args in [
        vec!["serve", "mcp"],
        vec!["--json", "serve", "mcp"],
        vec!["--root", ".", "--json", "serve", "mcp"],
        vec!["--root", ".", "--max-bytes", "0", "--json", "serve", "mcp"],
        vec!["--root", ".", "--max-bytes", "67108865", "serve", "mcp"],
        vec!["--root", ".", "serve", "mcp", "--invalid"],
    ] {
        let out = run(&args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!out.stderr.is_empty());
    }
    let out = run(&["serve", "mcp", "--help"]);
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("explicit --root"));
}
#[cfg(not(feature = "mcp"))]
#[test]
fn disabled_mcp_is_explicitly_unavailable_without_serving_or_stdout() {
    for args in [
        vec!["--root", ".", "serve", "mcp"],
        vec!["serve", "mcp", "--root", "."],
    ] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(3));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("mcp_unavailable"));
        assert!(String::from_utf8_lossy(&out.stderr).contains("--features mcp"));
    }
}
#[test]
fn mcp_capabilities_report_build_state_without_changing_normal_json() {
    let out = run(&["--json", "capabilities"]);
    assert!(out.status.success());
    let caps: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(caps["mcp"]["enabled"], cfg!(feature = "mcp"));
    assert_eq!(caps["mcp"]["command"], "serve mcp");
    assert_eq!(caps["mcp"]["explicit_root_required"], true);
    assert_eq!(caps["mcp"]["max_launch_input_bytes"], 64 * 1024 * 1024);
    assert_eq!(caps["mcp"]["stdout"], "protocol_only");
}
#[cfg(feature = "mcp")]
#[test]
fn feature_enabled_explicit_dot_and_global_root_after_command_serve_only_protocol() {
    use std::io::{BufRead, BufReader, Write};
    for args in [
        vec!["--root", ".", "serve", "mcp"],
        vec!["serve", "mcp", "--root", "."],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .current_dir(dir.path())
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        writeln!(input, "{}", serde_json::json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"cli-test","version":"1"}}})).unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        assert!(output.read_line(&mut line).unwrap() > 0);
        let initialized: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(initialized["jsonrpc"], "2.0");
        assert_eq!(initialized["id"], 0);
        assert!(initialized.get("result").is_some());
        writeln!(
            input,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        writeln!(
            input,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        assert!(output.read_line(&mut line).unwrap() > 0);
        let listed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(listed["jsonrpc"], "2.0");
        assert_eq!(listed["id"], 1);
        assert!(listed["result"]["tools"].is_array());
        drop(input);
        let rest = child.wait_with_output().unwrap();
        assert!(
            rest.status.success(),
            "{}",
            String::from_utf8_lossy(&rest.stderr)
        );
        assert!(rest.stderr.is_empty());
        let mut remaining = String::new();
        std::io::Read::read_to_string(&mut output, &mut remaining).unwrap();
        assert!(remaining.is_empty());
    }
}
#[cfg(feature = "mcp")]
#[test]
fn invalid_launch_root_fails_closed_on_stderr_only() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let out = run(&["--root", missing.to_str().unwrap(), "serve", "mcp"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("mcp_error"));
}

#[cfg(all(feature = "mcp", any(unix, windows)))]
#[test]
fn delimited_mcp_plan_convert_verify_match_real_cli() {
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Write};
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .current_dir(dir.path())
            .args(["--root", ".", "serve", "mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut input = child.0.stdin.take().unwrap();
    let mut output = BufReader::new(child.0.stdout.take().unwrap());
    {
        let mut exchange = |message: Value| -> Value {
            writeln!(input, "{message}").unwrap();
            input.flush().unwrap();
            let mut line = String::new();
            assert!(output.read_line(&mut line).unwrap() > 0);
            serde_json::from_str(&line).unwrap()
        };
        assert!(exchange(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"delimited-cli-parity","version":"1"}}})).get("result").is_some());
        // Notifications have no response; end the exchange borrow before sending one.
    }
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    input.flush().unwrap();
    let cli = |command: &str, format: &str, target: &str, against: bool| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fileforge"));
        c.current_dir(dir.path()).args([
            "--root", ".", "--json", command, "sample", "--format", format, "--to", target,
        ]);
        if against {
            c.args(["--against", "artifact"]);
        }
        let out = c.output().unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        )
    };
    let mut id = 1;
    for (format, sep) in [("csv", ','), ("tsv", '\t')] {
        let source = format!("\u{feff}private-cell-marker{sep}雪😀\nshort\n");
        std::fs::write(dir.path().join("sample"), &source).unwrap();
        for target in ["csv", "tsv"] {
            let (code, converted) = cli("convert", format, target, false);
            assert_eq!(code, 0);
            let artifact = converted["conversion"]["content"].as_str().unwrap();
            for command in ["plan", "convert", "verify"] {
                for mode in if command == "verify" {
                    vec!["match", "mismatch", "missing"]
                } else {
                    vec!["match"]
                } {
                    if mode == "missing" {
                        std::fs::remove_file(dir.path().join("artifact")).unwrap();
                    } else {
                        std::fs::write(
                            dir.path().join("artifact"),
                            if mode == "mismatch" {
                                format!("{artifact}different")
                            } else {
                                artifact.into()
                            },
                        )
                        .unwrap();
                    }
                    let (code, expected) = cli(command, format, target, command == "verify");
                    let mut args = json!({"input":"sample","format":format,"target":target});
                    if command == "verify" {
                        args["against"] = json!("artifact");
                    }
                    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":format!("fileforge_{command}"),"arguments":args}})).unwrap();
                    input.flush().unwrap();
                    let mut line = String::new();
                    assert!(output.read_line(&mut line).unwrap() > 0);
                    let response: Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(response["id"], id);
                    id += 1;
                    assert_eq!(response["result"]["isError"], code != 0);
                    let actual = &response["result"]["structuredContent"];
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
                        "against",
                        "verification",
                    ] {
                        assert_eq!(
                            actual.get(key),
                            expected.get(key),
                            "{format}/{target}/{command}/{mode}/{key}"
                        );
                    }
                    assert_eq!(actual["outputs"], json!([]));
                    assert!(actual.get("publication").is_none());
                    assert!(actual.get("output_sha256").is_none());
                    if command != "convert" {
                        assert!(!response.to_string().contains("private-cell-marker"));
                    }
                    assert_eq!(
                        serde_json::from_str::<Value>(
                            response["result"]["content"][0]["text"].as_str().unwrap()
                        )
                        .unwrap(),
                        *actual
                    );
                    assert_eq!(
                        std::fs::read_to_string(dir.path().join("sample")).unwrap(),
                        source
                    );
                    assert_eq!(
                        std::fs::read_dir(dir.path()).unwrap().count(),
                        if mode == "missing" { 1 } else { 2 }
                    );
                    if mode != "missing" {
                        assert_eq!(
                            std::fs::read_to_string(dir.path().join("artifact")).unwrap(),
                            if mode == "mismatch" {
                                format!("{artifact}different")
                            } else {
                                artifact.into()
                            }
                        );
                    }
                }
            }
        }
    }
    drop(input);
    assert!(child.0.wait().unwrap().success());
}
