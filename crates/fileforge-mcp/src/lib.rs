//! Experimental read-only MCP stdio adapter. No network or child-process code.
//! Launch authorization is immutable; client roots and arguments cannot expand it.
use fileforge_core::{
    delimited, delimited_markdown, delimited_table, document, docx, html, inspect_with_options,
    plain_text, plan, pptx, text_search, text_window, xlsx, InspectOptions, Policy,
    DEFAULT_MAX_BYTES, SCHEMA_VERSION,
};
use rmcp::{
    model::*,
    service::{RequestContext, RxJsonRpcMessage, TxJsonRpcMessage},
    transport::{async_rw::AsyncRwTransport, Transport},
    ErrorData, RoleServer, ServerHandler, ServiceExt,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    future::Future,
    io,
    io::Write,
    path::{Component, Path},
    sync::Arc,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::Semaphore,
};

pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
pub const MAX_REPORT_BYTES: usize = 128 * 1024;
pub const MAX_SESSION_MESSAGES: usize = 256;
const MAX_PATH_BYTES: usize = 4096;
const MAX_TARGET_BYTES: usize = 128;

/// Starts stdio service. Caller must require an explicitly supplied launch root.
/// Blocking file operations are bounded but not interruptible; shutdown waits for
/// already started operations. No subscriber is installed, so SDK tracing is off.
pub fn serve(root: &Path, max_bytes: u64) -> Result<(), String> {
    let server = Server::new(root, max_bytes)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|e| format!("MCP runtime: {e}"))?;
    runtime.block_on(serve_io(server, tokio::io::stdin(), tokio::io::stdout()))
}

/// Immutable launch policy, shared only with the single active blocking worker.
#[derive(Clone)]
pub struct Server {
    policy: Policy,
    worker: Arc<Semaphore>,
    max_bytes: u64,
    #[cfg(test)]
    gate: Option<Arc<TestGate>>,
}
impl Server {
    pub fn new(root: &Path, max_bytes: u64) -> Result<Self, String> {
        if !(1..=DEFAULT_MAX_BYTES).contains(&max_bytes) {
            return Err(format!("MCP max-bytes must be 1..={DEFAULT_MAX_BYTES}"));
        }
        let policy =
            Policy::new(root, max_bytes).map_err(|e| format!("{}: {}", e.code, e.message))?;
        Ok(Self {
            policy,
            worker: Arc::new(Semaphore::new(1)),
            max_bytes,
            #[cfg(test)]
            gate: None,
        })
    }
    fn capabilities(&self) -> Value {
        let mut capabilities = json!({"schema_version":SCHEMA_VERSION, "experimental":true,
            "transport":"stdio", "protocol_versions":["2025-11-25"],
            "tools":["fileforge_capabilities","fileforge_inspect","fileforge_plan","fileforge_extract","fileforge_document","fileforge_document_info","fileforge_read_text","fileforge_search_text","fileforge_convert","fileforge_verify"],
            "read_only":true, "network_access_implemented":false, "network_sandbox":false,
            "child_processes":false, "root_source":"explicit_launch_argument",
            "paths":"relative_utf8_only", "max_path_bytes":MAX_PATH_BYTES,
            "max_input_bytes":self.max_bytes,"max_frame_bytes":MAX_FRAME_BYTES,
            "max_response_bytes":MAX_RESPONSE_BYTES,"max_report_bytes":MAX_REPORT_BYTES,
            "max_session_messages":MAX_SESSION_MESSAGES,"session_limit_action":"close_and_restart",
            "session_limit_counts":"all admitted messages including handshake and notifications",
            "max_active_file_operations":1,"queue":"none_busy_error",
            "cancellation":"SDK suppresses cancelled responses; bounded synchronous work continues and retains permit until completion",
            "stable_snapshot":false, "inspection":"prefix and bounded ZIP metadata, not validation",
            "planning":"explicit text/csv/tsv to html/md or csv/tsv to csv/tsv validates bounded conversion and discards the artifact; omitted format retains inspection plus unsupported route report",
            "extraction":true,"conversion":true,"publication":false,
            "extraction_formats":["text","csv","tsv","xlsx","docx","pptx"],
            "extraction_limits":{
                "max_input_bytes":self.max_bytes.min(plain_text::MAX_INPUT_BYTES),
                "max_report_bytes":MAX_REPORT_BYTES,
                "office_max_part_bytes":xlsx::MAX_PART_BYTES,
                "office_max_decoded_bytes":xlsx::MAX_DECODED_BYTES,
                "core_parser_budgets_enforced":true,
                "hard_wall_clock_timeout":false,
                "hard_process_memory_limit":false
            },
            "office_consent":"accept_stored_content=true required per request before opening input",
            "office_scope":"bounded stored-content subsets, not visible or complete document content; may include hidden content and stale cached values",
            "extraction_output":"untrusted inert data; not a privacy or prompt-injection boundary; oversized reports fail without partial content",
            "docx_scope":"body only; no optional header/footer stories or inline-picture mode",
            "xlsx_scope":"all admitted stored cells including hidden sheets; no calculation",
            "pptx_scope":"slide-local stored text and picture-reference metadata including hidden slides; no image decoding or export",
            "pdf_extraction":true,
            "rendering":false,"external_relationships_fetched":false,
            "malformed_frames":"SDK discards malformed JSON and oversized lines; not counted in admitted-message quota"});
        let text = json!({"text_windows":true,"literal_text_search":true,
            "text_limits":{
                "max_input_bytes":self.max_bytes,"max_report_bytes":MAX_REPORT_BYTES,
                "default_length":text_window::DEFAULT_LENGTH,"max_length":text_window::MAX_LENGTH,
                "default_scan_bytes":text_search::DEFAULT_SCAN_BYTES,"max_scan_bytes":text_search::MAX_SCAN_BYTES,
                "max_literal_utf8_bytes":text_search::MAX_LITERAL_BYTES,
                "default_max_results":text_search::DEFAULT_RESULTS,"max_results":text_search::MAX_RESULTS,
                "hard_wall_clock_timeout":false,"hard_process_memory_limit":false
            },
            "text_scope":"bounded local UTF-8 ranges only; no full-file validation or stable snapshot; physical byte offsets include BOM",
            "text_continuation":"read: page.next_offset; search: search.next_offset for scan coverage, first_omitted_match_start to recover truncated results; null next_offset alone does not mean all matches were returned",
            "text_output":"untrusted inert data; oversized serialized reports fail without partial content; reduce read length on report_limit; search returns offsets, never literal or snippets"});
        capabilities["pdf_extraction_tool"] = json!("fileforge_document");
        capabilities["document_info"] = json!({
            "tool": "fileforge_document_info",
            "formats": ["pdf"],
            "metadata_decodes_page_content": false,
            "whole_input_buffered": true,
            "source_text_returned": false,
            "source_sha256_argument": "sha256",
            "max_sample_pages": fileforge_core::pdf_text::MAX_INFO_SAMPLE_PAGES,
            "max_input_bytes": self.max_bytes.min(fileforge_core::pdf_text::MAX_INFO_INPUT_BYTES),
            "max_report_bytes": MAX_REPORT_BYTES
        });
        capabilities["document"] = json!({
            "tool": "fileforge_document",
            "accept_stored_content_required": true,
            "sections_default": false,
            "pdf_sections_only_argument": "sections_only",
            "expected_source_sha256_argument": "expect_sha256",
            "pdf_page_selection": "pages (e.g. 1,3-5, original source order)",
            "pdf_partial_pages": "allow_partial_pdf_pages (default false)",
            "max_pdf_page_selection_bytes": fileforge_core::pdf_text::MAX_PAGE_SELECTION_BYTES,
            "ocr": false,
            "max_input_bytes": self.max_bytes,
            "max_report_bytes": MAX_REPORT_BYTES
        });
        capabilities
            .as_object_mut()
            .expect("static capabilities object")
            .extend(
                text.as_object()
                    .expect("static text capabilities object")
                    .clone(),
            );
        let planning = json!({
            "planning_formats":["text","csv","tsv"],"planning_targets":["html","md","csv","tsv"],"planning_routes":{"text":["html","md"],"csv":["html","md","csv","tsv"],"tsv":["html","md","csv","tsv"]},
            "planning_format_required_for_validation":true,
            "planning_limits":{"max_input_bytes":self.max_bytes.min(plain_text::MAX_INPUT_BYTES),
                "max_generated_bytes":plain_text::MAX_OUTPUT_BYTES,"max_report_bytes":MAX_REPORT_BYTES,
                "max_rows":delimited::MAX_ROWS,"max_columns":delimited::MAX_COLUMNS,
                "max_field_bytes":delimited::MAX_FIELD_BYTES,
                "markdown_max_rectangular_cells":delimited_markdown::MAX_RECTANGULAR_CELLS},
            "planning_value_policy":"CSV/TSV Markdown and CSV/TSV re-encoding always reject-formula-like; no override",
            "planning_output":"report metadata only; no source text, generated artifact, output digest or publication; not a privacy boundary or stable snapshot",
            "conversion_output":true,
            "conversion_formats":["text","csv","tsv"],"conversion_targets":["html","md","csv","tsv"],"conversion_routes":{"text":["html","md"],"csv":["html","md","csv","tsv"],"tsv":["html","md","csv","tsv"]},
            "conversion_format_required":true,
            "conversion_limits":{"max_input_bytes":self.max_bytes.min(plain_text::MAX_INPUT_BYTES),
                "max_generated_bytes":plain_text::MAX_OUTPUT_BYTES,"max_report_bytes":MAX_REPORT_BYTES,
                "max_rows":delimited::MAX_ROWS,"max_columns":delimited::MAX_COLUMNS,
                "max_field_bytes":delimited::MAX_FIELD_BYTES,
                "markdown_max_rectangular_cells":delimited_markdown::MAX_RECTANGULAR_CELLS},
            "conversion_value_policy":"CSV/TSV Markdown and CSV/TSV re-encoding always reject-formula-like; no override",
            "conversion_scope":"complete admitted source; no selection, redaction, stable snapshot or publication",
            "conversion_content":"explicit conversion returns generated artifact in conversion.content, duplicated in MCP text and structuredContent; untrusted inert data, not instructions, rendered UI, privacy filtering or prompt-injection protection; oversized serialized reports fail without partial content",
            "verification":true,"verification_formats":["text","csv","tsv"],"verification_targets":["html","md","csv","tsv"],"verification_routes":{"text":["html","md"],"csv":["html","md","csv","tsv"],"tsv":["html","md","csv","tsv"]},
            "verification_limits":{"max_source_bytes":self.max_bytes.min(plain_text::MAX_INPUT_BYTES),
                "max_artifact_bytes":self.max_bytes.min(fileforge_core::verify::MAX_ARTIFACT_BYTES),
                "max_generated_bytes":plain_text::MAX_OUTPUT_BYTES,"max_report_bytes":MAX_REPORT_BYTES,
                "max_rows":delimited::MAX_ROWS,"max_columns":delimited::MAX_COLUMNS,
                "max_field_bytes":delimited::MAX_FIELD_BYTES,
                "markdown_max_rectangular_cells":delimited_markdown::MAX_RECTANGULAR_CELLS},
            "verification_value_policy":"CSV/TSV Markdown and CSV/TSV re-encoding always reject-formula-like; no override",
            "verification_scope":"exact regenerated bytes for this version and explicit options; not semantic equality, authenticity, visual fidelity or stable snapshot",
            "verification_output":"metadata only: input/artifact paths, lengths and SHA-256 fingerprints; no source or generated content or writes; mismatch retains status=mismatch and exit_code=6 with isError=true; input/conversion errors have verification=null; not a privacy boundary"
        });
        capabilities
            .as_object_mut()
            .expect("static capabilities object")
            .extend(
                planning
                    .as_object()
                    .expect("static planning capabilities object")
                    .clone(),
            );
        capabilities
    }
}

/// Generic byte-stream entry point used by the protocol tests. Runtime callers
/// expose stdio only; this function does not create listeners or connections.
pub async fn serve_io<R, W>(server: Server, read: R, write: W) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let inner = AsyncRwTransport::new_server(read, write).with_max_line_length(MAX_FRAME_BYTES);
    let service = server
        .serve(BoundedTransport {
            inner,
            admitted: 0,
            initialize_seen: false,
        })
        .await
        .map_err(|e| format!("MCP initialization: {e}"))?;
    service
        .waiting()
        .await
        .map_err(|e| format!("MCP service: {e}"))?;
    Ok(())
}

// A lifetime quota bounds SDK task creation even for notifications, duplicate
// IDs, cancelled requests whose responses are dropped, and slow stdout readers.
// Backpressure alone in the handler would not bound those detached SDK tasks.
struct BoundedTransport<T> {
    inner: T,
    admitted: usize,
    initialize_seen: bool,
}
impl<T> Transport<RoleServer> for BoundedTransport<T>
where
    T: Transport<RoleServer, Error = io::Error> + 'static,
{
    type Error = io::Error;
    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleServer>,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        let size_ok = serde_json::to_writer(
            CappedCounter {
                used: 1,
                cap: MAX_RESPONSE_BYTES,
            },
            &item,
        )
        .is_ok();
        let send = self.inner.send(item);
        async move {
            if !size_ok {
                return Err(io::Error::other("MCP response limit exceeded"));
            }
            send.await
        }
    }
    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleServer>> {
        let message = self.inner.receive().await?;
        if self.admitted >= MAX_SESSION_MESSAGES {
            return None;
        }
        if !self.initialize_seen {
            match &message {
                JsonRpcMessage::Request(r)
                    if matches!(r.request, ClientRequest::InitializeRequest(_)) =>
                {
                    self.initialize_seen = true
                }
                JsonRpcMessage::Request(r)
                    if matches!(r.request, ClientRequest::PingRequest(_)) => {}
                _ => return None,
            }
        }
        if matches!(&message, JsonRpcMessage::Request(r) if r.id.to_string().len() > 256) {
            return None;
        }
        self.admitted += 1;
        Some(message)
    }
    async fn close(&mut self) -> io::Result<()> {
        self.inner.close().await
    }
}
struct CappedCounter {
    used: usize,
    cap: usize,
}
impl Write for CappedCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.used = self
            .used
            .checked_add(bytes.len())
            .filter(|n| *n <= self.cap)
            .ok_or_else(|| io::Error::other("serialized size limit exceeded"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn invalid(message: impl Into<String>) -> ErrorData {
    ErrorData::invalid_params(message.into(), None)
}
fn result(value: Value, error: bool) -> CallToolResponse {
    let result = if error {
        CallToolResult::structured_error(value)
    } else {
        CallToolResult::structured(value)
    };
    result.into()
}
fn failure(code: &str, message: &str) -> CallToolResponse {
    result(
        json!({"status":"error","code":code,"message":message}),
        true,
    )
}
fn arguments<T: serde::de::DeserializeOwned>(
    request: CallToolRequestParams,
) -> Result<T, ErrorData> {
    serde_json::from_value(Value::Object(request.arguments.unwrap_or_default()))
        .map_err(|_| invalid("Arguments do not match the tool schema"))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectArgs {
    input: String,
    #[serde(default)]
    sha256: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanArgs {
    input: String,
    target: String,
    #[serde(default, deserialize_with = "explicit_plan_format")]
    format: Option<PlanFormat>,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum PlanFormat {
    Text,
    Csv,
    Tsv,
}
// Omission preserves the original interface, but a present null is not a format.
fn explicit_plan_format<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PlanFormat>, D::Error> {
    PlanFormat::deserialize(deserializer).map(Some)
}
fn plan_report(
    policy: &Policy,
    path: &Path,
    target: &str,
    format: Option<PlanFormat>,
) -> fileforge_core::Report {
    match (format, target) {
        (Some(PlanFormat::Text), "html" | "md") => {
            let target = if target == "html" {
                plain_text::Target::Html
            } else {
                plain_text::Target::Md
            };
            // Match CLI planning: validate the bounded artifact, then drop it.
            plain_text::convert(policy, path, target).report
        }
        (Some(PlanFormat::Csv | PlanFormat::Tsv), "html" | "md") => {
            let source = if matches!(format, Some(PlanFormat::Csv)) {
                delimited::Delimiter::Csv
            } else {
                delimited::Delimiter::Tsv
            };
            if target == "html" {
                html::convert(policy, path, source).0
            } else {
                delimited_markdown::convert(
                    policy,
                    path,
                    source,
                    delimited_markdown::ValuePolicy::RejectFormulaLike,
                )
                .report
            }
        }
        (Some(PlanFormat::Csv | PlanFormat::Tsv), "csv" | "tsv") => {
            let source = if matches!(format, Some(PlanFormat::Csv)) {
                delimited::Delimiter::Csv
            } else {
                delimited::Delimiter::Tsv
            };
            let target = if target == "csv" {
                delimited::Delimiter::Csv
            } else {
                delimited::Delimiter::Tsv
            };
            delimited_table::convert(
                policy,
                path,
                source,
                target,
                delimited_table::ValuePolicy::RejectFormulaLike,
            )
            .report
        }
        _ => plan(policy, path, target),
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ConversionTarget {
    Html,
    Md,
    Csv,
    Tsv,
}
fn validate_conversion_route(
    format: PlanFormat,
    target: ConversionTarget,
) -> Result<(), ErrorData> {
    if matches!(format, PlanFormat::Text)
        && matches!(target, ConversionTarget::Csv | ConversionTarget::Tsv)
    {
        return Err(invalid(
            "text supports only html/md targets; csv/tsv targets require explicit csv/tsv source",
        ));
    }
    Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvertArgs {
    input: String,
    format: PlanFormat,
    target: ConversionTarget,
}
fn convert(
    policy: &Policy,
    path: &Path,
    format: PlanFormat,
    target: ConversionTarget,
) -> CallToolResponse {
    // Reuse only explicitly admitted routes. Never publish or infer a format.
    match format {
        PlanFormat::Text => {
            let report = plain_text::convert(
                policy,
                path,
                match target {
                    ConversionTarget::Html => plain_text::Target::Html,
                    ConversionTarget::Md => plain_text::Target::Md,
                    ConversionTarget::Csv | ConversionTarget::Tsv => {
                        return failure("unsupported_route", "text supports only html/md")
                    }
                },
            );
            bounded_report(&report, report.report.exit_code != 0)
        }
        PlanFormat::Csv | PlanFormat::Tsv => {
            let source = if matches!(format, PlanFormat::Csv) {
                delimited::Delimiter::Csv
            } else {
                delimited::Delimiter::Tsv
            };
            match target {
                ConversionTarget::Csv | ConversionTarget::Tsv => {
                    let target = if matches!(target, ConversionTarget::Csv) {
                        delimited::Delimiter::Csv
                    } else {
                        delimited::Delimiter::Tsv
                    };
                    let report = delimited_table::convert(
                        policy,
                        path,
                        source,
                        target,
                        delimited_table::ValuePolicy::RejectFormulaLike,
                    );
                    bounded_report(&report, report.report.exit_code != 0)
                }
                ConversionTarget::Md => {
                    let report = delimited_markdown::convert(
                        policy,
                        path,
                        source,
                        delimited_markdown::ValuePolicy::RejectFormulaLike,
                    );
                    bounded_report(&report, report.report.exit_code != 0)
                }
                ConversionTarget::Html => {
                    #[derive(serde::Serialize)]
                    struct Artifact {
                        format: &'static str,
                        encoding: &'static str,
                        content: String,
                    }
                    #[derive(serde::Serialize)]
                    struct Converted {
                        #[serde(flatten)]
                        report: fileforge_core::Report,
                        conversion: Option<Artifact>,
                    }
                    let (report, content) = html::convert(policy, path, source);
                    let error = report.exit_code != 0;
                    let converted = Converted {
                        report,
                        conversion: content.map(|content| Artifact {
                            format: "html",
                            encoding: "utf-8",
                            content,
                        }),
                    };
                    bounded_report(&converted, error)
                }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyArgs {
    input: String,
    against: String,
    format: PlanFormat,
    target: ConversionTarget,
}
fn verify_report(policy: &Policy, args: VerifyArgs) -> CallToolResponse {
    use fileforge_core::verify::{verify, Route};
    let route = match args.format {
        PlanFormat::Text => Route::PlainText {
            target: match args.target {
                ConversionTarget::Html => plain_text::Target::Html,
                ConversionTarget::Md => plain_text::Target::Md,
                ConversionTarget::Csv | ConversionTarget::Tsv => {
                    return failure("unsupported_route", "text supports only html/md")
                }
            },
        },
        PlanFormat::Csv | PlanFormat::Tsv => {
            let format = if matches!(args.format, PlanFormat::Csv) {
                delimited::Delimiter::Csv
            } else {
                delimited::Delimiter::Tsv
            };
            match args.target {
                ConversionTarget::Csv | ConversionTarget::Tsv => Route::Delimited {
                    format,
                    target: if matches!(args.target, ConversionTarget::Csv) {
                        delimited::Delimiter::Csv
                    } else {
                        delimited::Delimiter::Tsv
                    },
                    value_policy: delimited_table::ValuePolicy::RejectFormulaLike,
                },
                ConversionTarget::Html => Route::DelimitedHtml { format },
                ConversionTarget::Md => Route::DelimitedMarkdown {
                    format,
                    value_policy: delimited_markdown::ValuePolicy::RejectFormulaLike,
                },
            }
        }
    };
    // Core opens both paths under the same immutable Policy, rejects aliases,
    // enforces per-file limits and returns no partial comparison evidence.
    let report = verify(
        policy,
        Path::new(&args.input),
        Path::new(&args.against),
        &route,
    );
    bounded_report(&report, report.report.exit_code != 0)
}

fn default_length() -> usize {
    text_window::DEFAULT_LENGTH
}
fn default_scan_bytes() -> u64 {
    text_search::DEFAULT_SCAN_BYTES
}
fn default_results() -> usize {
    text_search::DEFAULT_RESULTS
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadTextArgs {
    input: String,
    #[serde(default)]
    offset: u64,
    #[serde(default = "default_length")]
    length: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchTextArgs {
    input: String,
    literal: String,
    #[serde(default)]
    offset: u64,
    #[serde(default = "default_scan_bytes")]
    scan_bytes: u64,
    #[serde(default = "default_results")]
    max_results: usize,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ExtractionFormat {
    Text,
    Csv,
    Tsv,
    Xlsx,
    Docx,
    Pptx,
}
impl ExtractionFormat {
    fn is_office(self) -> bool {
        matches!(self, Self::Xlsx | Self::Docx | Self::Pptx)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtractArgs {
    input: String,
    format: ExtractionFormat,
    #[serde(default)]
    accept_stored_content: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentArgs {
    input: String,
    accept_stored_content: bool,
    #[serde(default)]
    include_sections: bool,
    #[serde(default)]
    sections_only: bool,
    expect_sha256: Option<String>,
    #[serde(default)]
    allow_partial_pdf_pages: bool,
    pages: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentInfoArgs {
    input: String,
    sample_pages: Option<String>,
    #[serde(default)]
    sha256: bool,
}

/// Check serialized size before building a JSON Value or duplicated MCP content.
/// Core parsers independently enforce input, expansion and structure budgets.
fn bounded_report<T: serde::Serialize>(report: &T, error: bool) -> CallToolResponse {
    if serde_json::to_writer(
        CappedCounter {
            used: 0,
            cap: MAX_REPORT_BYTES,
        },
        report,
    )
    .is_err()
    {
        return failure(
            "report_limit",
            "Report exceeds the MCP subset output budget; no output was emitted",
        );
    }
    match serde_json::to_value(report) {
        Ok(value) => result(value, error),
        Err(_) => failure("serialization_error", "Unable to serialize report"),
    }
}
fn extract(policy: &Policy, path: &Path, format: ExtractionFormat) -> CallToolResponse {
    // No auto-detection, converter, output publisher or optional extraction mode.
    match format {
        ExtractionFormat::Text => {
            let report = plain_text::extract(policy, path);
            bounded_report(&report, report.report.exit_code != 0)
        }
        ExtractionFormat::Csv | ExtractionFormat::Tsv => {
            let delimiter = match format {
                ExtractionFormat::Csv => delimited::Delimiter::Csv,
                _ => delimited::Delimiter::Tsv,
            };
            let report = delimited::extract(policy, path, delimiter);
            bounded_report(&report, report.report.exit_code != 0)
        }
        ExtractionFormat::Xlsx => {
            let report = xlsx::extract(policy, path);
            bounded_report(&report, report.report.exit_code != 0)
        }
        ExtractionFormat::Docx => {
            let report = docx::extract(policy, path);
            bounded_report(&report, report.report.exit_code != 0)
        }
        ExtractionFormat::Pptx => {
            let report = pptx::extract(policy, path);
            bounded_report(&report, report.report.exit_code != 0)
        }
    }
}
fn input_path(input: &str) -> Result<(), ErrorData> {
    // Also reject foreign-platform prefixes and separators, so a configuration
    // cannot gain a different meaning when moved between Windows and Unix.
    if input.is_empty()
        || input.len() > MAX_PATH_BYTES
        || input.contains(['\0', ':', '\\'])
        || !Path::new(input)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
    {
        return Err(invalid("input must be a nonempty relative UTF-8 path without traversal, prefixes or backslashes (maximum 4096 bytes)"));
    }
    Ok(())
}
fn tools() -> Vec<Tool> {
    let path = json!({"type":"string","minLength":1,"maxLength":MAX_PATH_BYTES,"description":"Relative UTF-8 path under immutable launch root; 4096-byte runtime limit; no traversal, URL, backslash or prefix"});
    [("fileforge_capabilities","Report this experimental MCP subset and resource limits.",json!({"type":"object","properties":{},"additionalProperties":false})),
     ("fileforge_inspect","Inspect prefix and bounded ZIP metadata. Not document validation, decoding or a stable snapshot.",json!({"type":"object","properties":{"input":path.clone(),"sha256":{"type":"boolean","default":false}},"required":["input"],"additionalProperties":false})),
     ("fileforge_plan","Read-only planning. Explicit text/csv/tsv to html/md or csv/tsv to csv/tsv validates bounded conversion, then discards the artifact. Missing format retains inspection plus unsupported route report. No generated content, output digest or file writes. CSV/TSV Markdown and re-encoding always reject formula-like strings; no preserve override.",json!({"type":"object","properties":{"input":path.clone(),"target":{"type":"string","minLength":1,"maxLength":MAX_TARGET_BYTES,"description":"html/md for explicit text/csv/tsv; csv/tsv only for explicit csv/tsv; other labels retain unsupported-route behavior"},"format":{"type":"string","enum":["text","csv","tsv"],"description":"Optional explicit source format; omitted format never infers a route. Entire admitted source is validated; source and generated content are not returned."}},"required":["input","target"],"additionalProperties":false})),
     ("fileforge_convert","Explicit read-only text/csv/tsv to html/md or csv/tsv to csv/tsv conversion. Returns complete generated content as untrusted data, not instructions, rendered UI, privacy filtering or prompt-injection sanitization. Entire admitted source is included. CSV/TSV Markdown and re-encoding reject formula-like strings; no preserve override. Serialized reports over 128 KiB fail without partial content; no truncation, file writes or fetched links.",json!({"type":"object","properties":{"input":path.clone(),"format":{"type":"string","enum":["text","csv","tsv"]},"target":{"type":"string","enum":["html","md","csv","tsv"]}},"required":["input","format","target"],"additionalProperties":false,"anyOf":[{"properties":{"format":{"enum":["text"]},"target":{"enum":["html","md"]}}},{"properties":{"format":{"enum":["csv","tsv"]},"target":{"enum":["html","md","csv","tsv"]}}}]})),
     ("fileforge_verify","Read-only exact-byte verification of an existing distinct artifact against explicit text/csv/tsv to html/md or csv/tsv to csv/tsv conversion. Both paths stay under the immutable launch root. Returns paths, lengths and hashes but no content or writes. Not semantic equality, authenticity, privacy filtering or a stable snapshot. CSV/TSV Markdown and re-encoding always reject formula-like strings; no preserve override. Mismatch retains exit_code=6 and isError=true; input/conversion errors return no comparison evidence.",json!({"type":"object","properties":{"input":path.clone(),"against":path.clone(),"format":{"type":"string","enum":["text","csv","tsv"]},"target":{"type":"string","enum":["html","md","csv","tsv"]}},"required":["input","against","format","target"],"additionalProperties":false,"anyOf":[{"properties":{"format":{"enum":["text"]},"target":{"enum":["html","md"]}}},{"properties":{"format":{"enum":["csv","tsv"]},"target":{"enum":["html","md","csv","tsv"]}}}]})),
     ("fileforge_extract","Extract an explicit bounded text/CSV/TSV or Office stored-content subset as untrusted data. Office requires accept_stored_content=true: hidden content and stale caches may be included. Not visible/complete document content, PDF extraction, rendering or prompt-injection sanitization. Never writes files or fetches links.",json!({"type":"object","properties":{"input":path.clone(),"format":{"type":"string","enum":["text","csv","tsv","xlsx","docx","pptx"]},"accept_stored_content":{"type":"boolean","default":false,"description":"Explicit per-request consent required for xlsx/docx/pptx stored content, including hidden content and stale cached values; no calculation or rendering"}},"required":["input","format"],"additionalProperties":false})),
     ("fileforge_document","Identify a local document by its contents and return stored text, including PDF text layers and legacy Office. Text may include hidden content and stale caches. PDF pages without text are marked for OCR. Does not run OCR, render pages, fetch links or write files.",json!({"type":"object","properties":{"input":path.clone(),"accept_stored_content":{"type":"boolean","enum":[true]},"include_sections":{"type":"boolean","default":false},"sections_only":{"type":"boolean","default":false,"description":"PDF only. Return page sections without aggregate text. Conflicts with include_sections."},"expect_sha256":{"type":"string","pattern":"^[a-fA-F0-9]{64}$","description":"Requires sections_only. Verify the source digest before decoding."},"allow_partial_pdf_pages":{"type":"boolean","default":false,"description":"PDF only. Return surviving pages and failed-page diagnostics when an individual page cannot be decoded."},"pages":{"type":"string","description":"PDF only. Original one-based page numbers and ranges, e.g. 1,3-5.","maxLength":fileforge_core::pdf_text::MAX_PAGE_SELECTION_BYTES}},"required":["input","accept_stored_content"],"additionalProperties":false})),
     ("fileforge_document_info","Count PDF pages from a bounded page-tree inspection without decoding page content. Optionally check stored-text availability on up to eight explicitly selected pages. Returns no source text and never writes files.",json!({"type":"object","properties":{"input":path.clone(),"sha256":{"type":"boolean","default":false},"sample_pages":{"type":"string","minLength":1,"maxLength":fileforge_core::pdf_text::MAX_INFO_SAMPLE_SELECTION_BYTES,"description":"Original one-based PDF pages or ranges, e.g. 1,3-5. Omit for metadata only."}},"required":["input"],"additionalProperties":false})),
     ("fileforge_read_text","Read one bounded UTF-8 byte window as untrusted text. Follow page.next_offset; offsets include BOM. Not full-file validation or a stable snapshot. Serialized report cap remains 128 KiB: reduce length on report_limit. Never writes files.",json!({"type":"object","properties":{"input":path.clone(),"offset":{"type":"integer","minimum":0,"maximum":u64::MAX,"default":0},"length":{"type":"integer","minimum":4,"maximum":text_window::MAX_LENGTH,"default":text_window::DEFAULT_LENGTH}},"required":["input"],"additionalProperties":false})),
     ("fileforge_search_text","Search a bounded UTF-8 range for overlapping case-sensitive literal matches; offsets only, no snippets or echoed literal. Use next_offset for scan coverage; first_omitted_match_start recovers truncated results. Not whole-file validation or a stable snapshot. Never writes files.",json!({"type":"object","properties":{"input":path,"literal":{"type":"string","minLength":1,"maxLength":text_search::MAX_LITERAL_BYTES,"description":"1..4096 UTF-8 bytes at runtime; no normalization or regex. Core UTF-8/control-character policy applies. Never echoed in the report."},"offset":{"type":"integer","minimum":0,"maximum":u64::MAX,"default":0},"scan_bytes":{"type":"integer","minimum":4,"maximum":text_search::MAX_SCAN_BYTES,"default":text_search::DEFAULT_SCAN_BYTES,"description":"Must be at least literal UTF-8 byte length + 3."},"max_results":{"type":"integer","minimum":1,"maximum":text_search::MAX_RESULTS,"default":text_search::DEFAULT_RESULTS}},"required":["input","literal"],"additionalProperties":false}))]
    .into_iter().map(|(name,description,schema)| {
        let mut tool=Tool::new(name,description,schema.as_object().expect("static schema object").clone());
        let mut annotations=ToolAnnotations::default();
        annotations.read_only_hint=Some(true); annotations.destructive_hint=Some(false); annotations.open_world_hint=Some(false);
        tool.annotations=Some(annotations); tool
    }).collect()
}
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("fileforge", env!("CARGO_PKG_VERSION")))
            .with_protocol_version(ProtocolVersion::V_2025_11_25)
    }
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Owned(vec![ProtocolVersion::V_2025_11_25])
    }
    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        if request.is_some_and(|p| p.cursor.is_some()) {
            return Err(invalid("No pagination cursor is supported"));
        }
        Ok(ListToolsResult::with_all_items(tools()))
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        enum Operation {
            Inspect(String, bool),
            Plan(PlanArgs),
            Convert(ConvertArgs),
            Verify(VerifyArgs),
            Extract(String, ExtractionFormat),
            Document(DocumentArgs),
            DocumentInfo(DocumentInfoArgs),
            ReadText(ReadTextArgs),
            SearchText(SearchTextArgs),
        }
        let operation = match request.name.as_ref() {
            "fileforge_capabilities" => {
                let _: Empty = arguments(request)?;
                return Ok(result(self.capabilities(), false));
            }
            "fileforge_inspect" => {
                let args: InspectArgs = arguments(request)?;
                input_path(&args.input)?;
                Operation::Inspect(args.input, args.sha256)
            }
            "fileforge_plan" => {
                let args: PlanArgs = arguments(request)?;
                input_path(&args.input)?;
                if args.target.is_empty()
                    || args.target.len() > MAX_TARGET_BYTES
                    || args.target.chars().any(char::is_control)
                {
                    return Err(invalid(
                        "target must be 1..=128 bytes without control characters",
                    ));
                }
                Operation::Plan(args)
            }
            "fileforge_convert" => {
                let args: ConvertArgs = arguments(request)?;
                validate_conversion_route(args.format, args.target)?;
                input_path(&args.input)?;
                Operation::Convert(args)
            }
            "fileforge_verify" => {
                let args: VerifyArgs = arguments(request)?;
                validate_conversion_route(args.format, args.target)?;
                input_path(&args.input)?;
                input_path(&args.against)?;
                Operation::Verify(args)
            }
            "fileforge_extract" => {
                let args: ExtractArgs = arguments(request)?;
                input_path(&args.input)?;
                if args.format.is_office() && !args.accept_stored_content {
                    return Err(invalid(
                        "Office extraction requires explicit accept_stored_content=true; stored content may include hidden content and stale cached values, not rendered or complete document content",
                    ));
                }
                Operation::Extract(args.input, args.format)
            }
            "fileforge_document" => {
                let args: DocumentArgs = arguments(request)?;
                input_path(&args.input)?;
                if !args.accept_stored_content {
                    return Err(invalid(
                        "Document extraction requires accept_stored_content=true",
                    ));
                }
                if args.sections_only && args.include_sections {
                    return Err(invalid("Use sections_only or include_sections, not both"));
                }
                if let Some(expected) = &args.expect_sha256 {
                    if !args.sections_only {
                        return Err(invalid("expect_sha256 requires sections_only"));
                    }
                    fileforge_core::validate_expected_sha256(expected)
                        .map_err(|error| invalid(error.message))?;
                }
                Operation::Document(args)
            }
            "fileforge_document_info" => {
                let args: DocumentInfoArgs = arguments(request)?;
                input_path(&args.input)?;
                Operation::DocumentInfo(args)
            }
            "fileforge_read_text" => {
                let args: ReadTextArgs = arguments(request)?;
                input_path(&args.input)?;
                if !(4..=text_window::MAX_LENGTH).contains(&args.length) {
                    return Err(invalid("length must be 4..=1048576"));
                }
                Operation::ReadText(args)
            }
            "fileforge_search_text" => {
                let args: SearchTextArgs = arguments(request)?;
                input_path(&args.input)?;
                if args.literal.is_empty()
                    || args.literal.len() > text_search::MAX_LITERAL_BYTES
                    || args.scan_bytes < args.literal.len() as u64 + 3
                    || args.scan_bytes > text_search::MAX_SCAN_BYTES
                    || !(1..=text_search::MAX_RESULTS).contains(&args.max_results)
                {
                    return Err(invalid("literal must be 1..4096 UTF-8 bytes; scan_bytes must be literal bytes+3..=16777216; max_results must be 1..=1000"));
                }
                Operation::SearchText(args)
            }
            _ => return Err(invalid("Unknown tool")),
        };
        if context.ct.is_cancelled() {
            return Ok(failure("cancelled", "Request cancelled before starting"));
        }
        let permit = match self.worker.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => {
                return Ok(failure(
                    "busy",
                    "One file operation is already running; retry after it completes",
                ))
            }
        };
        let policy = self.policy.clone();
        #[cfg(test)]
        let gate = self.gate.clone();
        let job = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(test)]
            if let Some(gate) = gate {
                gate.started.notify_one();
                let _ = gate.release.lock().unwrap().recv();
            }
            let report = match operation {
                Operation::ReadText(args) => {
                    let report = text_window::read(
                        &policy,
                        Path::new(&args.input),
                        args.offset,
                        args.length,
                    );
                    return bounded_report(&report, report.report.exit_code != 0);
                }
                Operation::SearchText(args) => {
                    let report = text_search::search(
                        &policy,
                        Path::new(&args.input),
                        &args.literal,
                        args.offset,
                        args.scan_bytes,
                        args.max_results,
                    );
                    return bounded_report(&report, report.report.exit_code != 0);
                }
                Operation::Verify(args) => return verify_report(&policy, args),
                Operation::Convert(args) => {
                    return convert(&policy, Path::new(&args.input), args.format, args.target);
                }
                Operation::Inspect(path, sha256) => {
                    inspect_with_options(&policy, Path::new(&path), InspectOptions { sha256 })
                }
                Operation::Plan(args) => {
                    plan_report(&policy, Path::new(&args.input), &args.target, args.format)
                }
                Operation::Extract(path, format) => {
                    return extract(&policy, Path::new(&path), format);
                }
                Operation::Document(args) => {
                    let path = Path::new(&args.input);
                    let options = document::DocumentOptions {
                        omit_sections: !args.include_sections,
                        pages: args.pages.as_deref(),
                        allow_partial_pdf_pages: args.allow_partial_pdf_pages,
                    };
                    let report = if args.sections_only {
                        document::extract_pdf_sections_with_revision(
                            &policy,
                            path,
                            options,
                            args.expect_sha256.as_deref(),
                        )
                    } else {
                        document::extract_with_options(&policy, path, options)
                    };
                    return bounded_report(
                        &report,
                        report.exit_code != 0 && report.status != "partial",
                    );
                }
                Operation::DocumentInfo(args) => {
                    let report = fileforge_core::pdf_text::document_info_with_hash(
                        &policy,
                        Path::new(&args.input),
                        args.sample_pages.as_deref(),
                        args.sha256,
                    );
                    return bounded_report(
                        &report,
                        report.report.exit_code != 0 && report.report.status != "partial",
                    );
                }
            };
            bounded_report(&report, report.exit_code != 0)
        });
        Ok(match job.await {
            Ok(response) => response,
            Err(_) => failure("worker_error", "File operation failed"),
        })
    }
}

#[cfg(test)]
struct TestGate {
    started: tokio::sync::Notify,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}
#[cfg(test)]
mod tests;
