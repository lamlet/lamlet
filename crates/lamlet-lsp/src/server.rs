use crossbeam_channel::Sender;
use lamlet::format::{format_document, Style};
use lamlet::source::SourceFile;
use lamlet::{NativeRegistry, Options, Prelude};
use lsp_server::{ErrorCode, Message, Notification, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
    Notification as LspNotification, PublishDiagnostics,
};
use lsp_types::request::{DocumentSymbolRequest, Formatting, Request as _};
use lsp_types::DocumentSymbolResponse::Nested;
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DocumentFormattingParams, DocumentSymbolParams, OneOf, PublishDiagnosticsParams,
    ServerCapabilities, TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions,
    TextEdit, Uri,
};
use std::collections::HashMap;
use std::rc::Rc;

use crate::server::helper::{all_doc, complain_response, diagnostics, get_symbols};

pub fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        document_formatting_provider: Some(OneOf::Left(true)),
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                ..Default::default()
            },
        )),
        document_symbol_provider: Some(OneOf::Left(true)),
        ..Default::default()
    }
}

struct Document {
    version: i32,
    text: String,
}

pub struct Server {
    prelude: Prelude,
    documents: HashMap<Uri, Document>,
    sender: Sender<Message>,
}

impl Server {
    pub fn new(sender: Sender<Message>) -> Server {
        let prelude = Prelude::new(
            Rc::new(lamlet_doc::resolver()),
            Rc::new(NativeRegistry::new()),
            &Options::default(),
        );
        Server {
            prelude: prelude.expect("the embedded std checks on its own"),
            documents: HashMap::new(),
            sender,
        }
    }

    // This is for testing when there is no channel needed
    #[cfg(test)]
    fn new_dummy() -> Server {
        let prelude = Prelude::new(
            Rc::new(lamlet_doc::resolver()),
            Rc::new(NativeRegistry::new()),
            &Options::default(),
        );
        Server {
            prelude: prelude.expect("the embedded std checks on its own"),
            documents: HashMap::new(),
            sender: crossbeam_channel::unbounded().0,
        }
    }

    /// Give response to request
    pub fn request(&mut self, request: lsp_server::Request) -> Response {
        match request.method.as_str() {
            Formatting::METHOD => self.handle_format(request.id, request.params),
            DocumentSymbolRequest::METHOD => {
                self.handle_document_symbol(request.id, request.params)
            }
            _ => Response::new_err(
                request.id,
                ErrorCode::MethodNotFound as i32,
                format!("`{}` is not supported", request.method),
            ),
        }
    }

    /// Handle a incoming notification.
    /// Unknown/unimplemented ones are ignored.
    pub fn notification(&mut self, notification: Notification) {
        let Notification { method, params } = notification;
        let handled = match method.as_str() {
            DidOpenTextDocument::METHOD => serde_json::from_value(params).map(|p| self.did_open(p)),
            DidChangeTextDocument::METHOD => {
                serde_json::from_value(params).map(|p| self.did_change(p))
            }
            DidCloseTextDocument::METHOD => {
                serde_json::from_value(params).map(|p| self.did_close(p))
            }
            _ => Ok(()),
        };
        if let Err(e) = handled {
            eprintln!("lamlet-lsp: malformed `{method}`: {e}");
        }
    }

    pub fn send_notification<N: LspNotification>(&self, params: N::Params) {
        let note = Notification::new(N::METHOD.into(), params);
        if let Err(e) = self.sender.send(note.into()) {
            eprintln!("lamlet-lsp: failed to send `{}`: {e}", N::METHOD)
        }
    }

    fn did_open(&mut self, params: DidOpenTextDocumentParams) {
        let d = params.text_document;
        self.update(
            d.uri,
            Document {
                version: d.version,
                text: d.text,
            },
        );
    }

    fn did_change(&mut self, mut params: DidChangeTextDocumentParams) {
        if let Some(change) = params.content_changes.pop() {
            let d = params.text_document;
            self.update(
                d.uri,
                Document {
                    version: d.version,
                    text: change.text,
                },
            );
        }
    }

    fn did_close(&mut self, params: DidCloseTextDocumentParams) {
        self.documents.remove(&params.text_document.uri);
        self.send_notification::<PublishDiagnostics>(PublishDiagnosticsParams::new(
            params.text_document.uri,
            Vec::new(),
            None,
        ))
    }

    fn update(&mut self, uri: Uri, document: Document) {
        let diag = match self
            .prelude
            .check(SourceFile::new(uri.as_str(), &document.text))
        {
            Ok(_) => {
                eprintln!("No failure for file {}", uri.as_str());
                Vec::new()
            }
            Err(failure) => diagnostics(&failure, uri.as_str()),
        };

        let version = document.version;
        self.send_notification::<PublishDiagnostics>(PublishDiagnosticsParams::new(
            uri.clone(),
            diag,
            Some(version),
        ));
        self.documents.insert(uri, document);
    }

    fn handle_document_symbol(&self, id: RequestId, params: serde_json::Value) -> Response {
        let Ok(param) = serde_json::from_value::<DocumentSymbolParams>(params.clone()) else {
            return complain_response(ErrorCode::InvalidParams, DocumentSymbolRequest::METHOD, id);
        };
        let Some(doc) = self.documents.get(&param.text_document.uri) else {
            return complain_response(ErrorCode::InvalidRequest, DocumentSymbolRequest::METHOD, id);
        };
        Response::new_ok(id, Nested(get_symbols(&doc.text)))
    }

    fn handle_format(&mut self, id: RequestId, params: serde_json::Value) -> Response {
        let Ok(param) = serde_json::from_value::<DocumentFormattingParams>(params.clone()) else {
            return complain_response(ErrorCode::InvalidParams, Formatting::METHOD, id);
        };
        let Some(doc) = self.documents.get(&param.text_document.uri) else {
            return complain_response(ErrorCode::InvalidRequest, Formatting::METHOD, id);
        };
        let result = if let Ok(formatted) = format_document(
            &doc.text,
            Style {
                indent: param.options.tab_size as usize,
                ..Default::default()
            },
        ) {
            if formatted == doc.text {
                None
            } else {
                Some(vec![TextEdit {
                    range: all_doc(&doc.text),
                    new_text: formatted,
                }])
            }
        } else {
            None
        };
        Response::new_ok(id, result)
    }
}

mod helper {

    use lamlet::source::{scan_document, RegionKind, Segment};
    use lamlet::syntax::Item::Decls;
    use lamlet::syntax::{parse_region, Expr, ImportKind};
    use lamlet::Failure;
    use lamlet::{source::Span, syntax::Decl};
    use lsp_server::{ErrorCode, RequestId, Response};
    use lsp_types::{Diagnostic, DiagnosticSeverity, DocumentSymbol, Position, Range, SymbolKind};

    pub fn complain_response(err: ErrorCode, method: &str, id: RequestId) -> Response {
        Response::new_err(
            id,
            err as i32,
            format!("Request ${method} failed: {}", err as i32),
        )
    }

    pub fn get_symbols(text: &str) -> Vec<DocumentSymbol> {
        let mut ans: Vec<DocumentSymbol> = Vec::new();
        if let Ok(segs) = scan_document(0, text) {
            for s in segs.iter() {
                if let Segment::Region {
                    kind: RegionKind::Bracket,
                    inner,
                    ..
                } = s
                {
                    if let Ok(Decls(items)) = parse_region(
                        0,
                        RegionKind::Bracket,
                        &text[inner.start as usize..inner.end as usize],
                        inner.start as usize,
                    ) {
                        for decl in items {
                            ans.push(mk_document_symbol(text, decl));
                        }
                    }
                }
            }
        }
        ans
    }
    fn mk_document_symbol(text: &str, decl: Decl) -> DocumentSymbol {
        #[allow(deprecated)]
        match decl {
            Decl::Def {
                name,
                name_span,
                init: Expr::Lambda(_, params, ..),
                span,
                ..
            } => DocumentSymbol {
                name,
                detail: fmt_param(&params),
                kind: SymbolKind::FUNCTION,
                range: range(text, span),
                selection_range: range(text, name_span),
                deprecated: None,
                tags: None,
                children: None,
            },
            Decl::Def {
                name,
                name_span,
                span,
                ..
            } => DocumentSymbol {
                name,
                detail: None,
                kind: SymbolKind::VARIABLE,
                range: range(text, span),
                selection_range: range(text, name_span),
                deprecated: None,
                tags: None,
                children: None,
            },
            Decl::Import {
                kind,
                package,
                alias,
                span,
            } => {
                let (name, detail) = match kind {
                    ImportKind::Qualified => (package, "Import".into()),
                    ImportKind::Wildcard => (package, "Import*".into()),
                    ImportKind::Alias => {
                        let detail = format!("ImportAs {package}");
                        (alias.unwrap_or(package), detail)
                    }
                };
                DocumentSymbol {
                    name,
                    detail: Some(detail),
                    kind: SymbolKind::MODULE,
                    range: range(text, span),
                    selection_range: range(text, span),

                    deprecated: None,
                    tags: None,
                    children: None,
                }
            }
            Decl::Native {
                name,
                name_span,
                api_id,
                availability,
                span,
                ..
            } => DocumentSymbol {
                name,
                detail: Some(format!("{api_id} ({})", availability.as_str())),
                kind: SymbolKind::FUNCTION,
                range: range(text, span),
                selection_range: range(text, name_span),
                deprecated: None,
                tags: None,
                children: None,
            },
            Decl::NativeType {
                name,
                name_span,
                type_id,
                span,
                ..
            } => DocumentSymbol {
                name,
                detail: Some(type_id),
                kind: SymbolKind::STRUCT,
                tags: None,
                deprecated: None,
                range: range(text, span),
                selection_range: range(text, name_span),
                children: None,
            },
            Decl::Macro {
                name,
                name_span,
                clauses,
                span,
                ..
            } => DocumentSymbol {
                name,
                detail: Some(format!(
                    "{} clause{}",
                    clauses.len(),
                    if clauses.len() == 1 { "" } else { "s" }
                )),
                kind: SymbolKind::FUNCTION,
                tags: None,
                deprecated: None,
                range: range(text, span),
                selection_range: range(text, name_span),
                children: None,
            },
            Decl::Type {
                name,
                name_span,
                params,
                span,
                ..
            } => DocumentSymbol {
                name,
                detail: fmt_param(&params),
                kind: SymbolKind::STRUCT,
                tags: None,
                deprecated: None,
                range: range(text, span),
                selection_range: range(text, name_span),
                children: None,
            },
        }
    }

    fn fmt_param(params: &[(String, Span)]) -> Option<String> {
        let names: Vec<&str> = params.iter().map(|(p, _)| p.as_str()).collect();
        (!names.is_empty()).then(|| format!("{{{}}}", names.join(" ")))
    }

    pub fn diagnostics(failure: &Failure, uri: &str) -> Vec<Diagnostic> {
        let mut ans = Vec::with_capacity(failure.diagnostics.len());
        // first file is always std.lam
        let Some((fid, file)) = failure
            .sources
            .files
            .iter()
            .enumerate()
            .find(|(_, f)| f.name == uri)
        else {
            return ans;
        };
        for diag in &failure.diagnostics {
            ans.push(Diagnostic {
                range: if let Some(span) = diag.span {
                    if span.file as usize == fid {
                        range(&file.text, span)
                    } else {
                        diag.notes
                            .iter()
                            .find_map(|(_, span)| {
                                (*span)
                                    .filter(|s| s.file as usize == fid)
                                    .map(|s| range(&file.text, s))
                            })
                            .unwrap_or_default()
                    }
                } else {
                    Range::default()
                },
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some("lamlet".into()),
                message: diag.message.clone(),
                ..Default::default()
            });
        }
        ans
    }

    fn position(text: &str, offset: usize) -> Position {
        let slice = &text[..offset];
        Position {
            line: slice.matches('\n').count() as u32,
            character: slice[slice.rfind('\n').map(|p| p + 1).unwrap_or(0)..]
                .encode_utf16()
                .count() as u32,
        }
    }

    pub(super) fn range(text: &str, span: Span) -> Range {
        Range {
            start: position(text, span.start as usize),
            end: position(text, span.end as usize),
        }
    }

    pub fn all_doc(text: &str) -> Range {
        Range {
            start: position(text, 0),
            end: position(text, text.len()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::server::Server;
        use lamlet::source::{DiagKind, Diagnostic as LamDiag, SourceFile, SourceMap};
        use lsp_server::{ErrorCode, Message, Notification};
        use lsp_types::{
            notification::{
                DidCloseTextDocument, DidOpenTextDocument, Notification as LspNotification,
                PublishDiagnostics,
            },
            request::{Formatting, Request as _},
            DidCloseTextDocumentParams, DidOpenTextDocumentParams, DocumentFormattingParams,
            FormattingOptions, PublishDiagnosticsParams, TextDocumentIdentifier, TextEdit, Uri,
        };
        use std::rc::Rc;

        #[test]
        fn position_counts_lines_and_utf16() {
            let text = "猫猫\n😼x";
            assert_eq!(position(text, 0), Position::new(0, 0));
            assert_eq!(position(text, "猫".len()), Position::new(0, 1));
            assert_eq!(position(text, "猫猫".len()), Position::new(0, 2));
            assert_eq!(position(text, "猫猫\n".len()), Position::new(1, 0));
            assert_eq!(position(text, text.find('x').unwrap()), Position::new(1, 2));
            assert_eq!(position(text, text.len()), Position::new(1, 3));
        }

        #[test]
        fn position_handles_empty_and_newline_edges() {
            assert_eq!(position("", 0), Position::new(0, 0));

            let trailing = "ab\n";
            assert_eq!(position(trailing, 2), Position::new(0, 2));
            assert_eq!(position(trailing, trailing.len()), Position::new(1, 0));

            let blank_lines = "\n\nx";
            assert_eq!(position(blank_lines, 0), Position::new(0, 0));
            assert_eq!(position(blank_lines, 1), Position::new(1, 0));
            assert_eq!(position(blank_lines, 2), Position::new(2, 0));
        }

        #[test]
        fn position_handles_crlf() {
            let text = "a😼\r\nb\r\n";
            assert_eq!(position(text, "a😼".len()), Position::new(0, 3));
            assert_eq!(position(text, text.find('b').unwrap()), Position::new(1, 0));
            assert_eq!(
                position(text, text.find('b').unwrap() + 1),
                Position::new(1, 1)
            );
            assert_eq!(position(text, text.len()), Position::new(2, 0));
        }

        #[test]
        fn range_converts_single_and_multiline_spans() {
            let text = "猫猫\n${+ 😼 1}";
            let emoji = text.find('😼').unwrap();
            assert_eq!(
                range(text, Span::new(0, emoji, emoji + '😼'.len_utf8())),
                Range::new(Position::new(1, 4), Position::new(1, 6)),
            );

            let multi = "${+\n  1\n  😼}";
            assert_eq!(
                range(multi, Span::new(0, 0, multi.len())),
                Range::new(Position::new(0, 0), Position::new(2, 5)),
            );
        }
        #[test]
        fn test_failure_diagnostics() {
            let mut sources = SourceMap::default();
            let std_id = sources.add("<std>/std.lam", "...");
            let doc_id = sources.add("file:///t.lam", "呜呜\n${猫猫似了}");
            let failure = Failure {
                diagnostics: vec![LamDiag::new(
                    DiagKind::Static,
                    "pujipa",
                    Some(Span::new(std_id, 5000, 5010)),
                )
                .note("in map", Some(Span::new(std_id, 9999, 10005)))
                .note("in doc", Some(Span::new(doc_id, 9, 21)))],
                sources: Rc::new(sources),
            };
            let d = diagnostics(&failure, "file:///t.lam");
            assert_eq!(d.len(), 1);
            d.iter().for_each(|d| {
                assert_eq!(d.source.as_deref(), Some("lamlet"));
                assert_eq!(d.severity, Some(DiagnosticSeverity::ERROR));
                assert_eq!(d.message, "pujipa");
                assert_eq!(
                    d.range,
                    Range::new(Position::new(1, 2), Position::new(1, 6))
                );
            });
        }

        #[test]
        fn test_failure_parse_one_file() {
            let uri = "file:///a.lam";
            let src = "猫猫\n$[Import* std]\n${+ 1 \"鱼干\"}";
            let f = SourceFile::new(uri, src);
            let d = diagnostics(
                &Server::new_dummy()
                    .prelude
                    .check(f)
                    .err()
                    .expect("This file should produce failure, but it didn't!"),
                uri,
            );
            assert_eq!(d.len(), 1);
            {
                let d = &d[0];
                assert_eq!(d.source.as_deref(), Some("lamlet"));
                assert_eq!(d.severity, Some(DiagnosticSeverity::ERROR));
                assert_eq!(
                    d.message,
                    "argument 2: type mismatch: `Int` versus `String`"
                );
                assert_eq!(
                    d.range,
                    Range::new(Position::new(2, 6), Position::new(2, 10))
                );
            }
        }

        #[test]
        fn test_failure_parse_across_file() {
            let uri = "file:///b.lam";
            let src = "$[Import* std]\n$[% {map {' {'}} head}]";
            let f = SourceFile::new(uri, src);
            let d = diagnostics(
                &Server::new_dummy()
                    .prelude
                    .check(f)
                    .err()
                    .expect("This file should produce failure, but it didn't!"),
                uri,
            );
            assert_eq!(d.len(), 1);
            {
                let d = &d[0];
                assert_eq!(d.source.as_deref(), Some("lamlet"));
                assert_eq!(d.severity, Some(DiagnosticSeverity::ERROR));
                assert_eq!(d.message, "head of an empty list");
                assert_eq!(
                    d.range,
                    Range::new(Position::new(1, 4), Position::new(1, 22))
                );
            }
        }

        #[test]
        fn test_lsp_diag() {
            let (tx, rx) = crossbeam_channel::unbounded();
            let mut server = Server::new(tx);
            let uri: Uri = "file:///t.lam".parse().unwrap();

            server.notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                DidOpenTextDocumentParams {
                    text_document: lsp_types::TextDocumentItem::new(
                        uri.clone(),
                        "lamlet".into(),
                        1,
                        "${+ 1 \"鱼干\"}".into(),
                    ),
                },
            ));

            let Message::Notification(note) = rx.try_recv().unwrap() else {
                panic!()
            };
            let published: PublishDiagnosticsParams =
                note.extract(PublishDiagnostics::METHOD).unwrap();
            assert_eq!(published.diagnostics.len(), 1);
        }

        fn open_doc(server: &mut Server, uri: &Uri, version: i32, text: &str) {
            server.notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                DidOpenTextDocumentParams {
                    text_document: lsp_types::TextDocumentItem::new(
                        uri.clone(),
                        "lamlet".into(),
                        version,
                        text.into(),
                    ),
                },
            ));
        }

        fn format_req(id: i32, uri: &Uri, tab_size: u32) -> lsp_server::Request {
            lsp_server::Request::new(
                id.into(),
                Formatting::METHOD.into(),
                DocumentFormattingParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    options: FormattingOptions {
                        tab_size,
                        insert_spaces: true,
                        ..Default::default()
                    },
                    work_done_progress_params: Default::default(),
                },
            )
        }

        #[test]
        fn test_lsp_formatting_edits_and_utf16_range() {
            let mut server = Server::new_dummy();
            let uri: Uri = "file:///fmt.lam".parse().unwrap();
            // Typecheck fails (`Int` vs `String`), yet `update` still stores the file and
            // syntax-level formatting still works; trailing emoji checks UTF-16 `all_doc` end.
            open_doc(&mut server, &uri, 1, "猫猫\n${+   1\n    \"鱼干\"} 😼");

            let resp = server.request(format_req(1, &uri, 4));
            let edits: Option<Vec<TextEdit>> =
                serde_json::from_value(resp.response_result.unwrap()).unwrap();
            assert_eq!(
                edits,
                Some(vec![TextEdit {
                    range: Range::new(Position::new(0, 0), Position::new(2, 12)),
                    new_text: "猫猫\n${+ 1 \"鱼干\"} 😼".into(),
                }])
            );
        }

        #[test]
        fn test_lsp_formatting_respects_tab_size() {
            let mut server = Server::new_dummy();
            let uri: Uri = "file:///indent.lam".parse().unwrap();
            let long = "$[# handler {^ {click} [# a {step1 click}] [# b {step2 a}] [# c {step3 b}] {+ {+ a b} {+ c 1000000000000}}}]\n";
            open_doc(&mut server, &uri, 1, long);

            let resp2 = server.request(format_req(1, &uri, 2));
            let edits2: Vec<TextEdit> =
                serde_json::from_value::<Option<Vec<TextEdit>>>(resp2.response_result.unwrap())
                    .unwrap()
                    .unwrap();
            let lines2: Vec<&str> = edits2[0].new_text.lines().collect();
            assert_eq!(lines2[0], "$[# handler {^ {click}");
            assert_eq!(lines2[1], "  [# a {step1 click}]");

            let resp4 = server.request(format_req(2, &uri, 4));
            let edits4: Vec<TextEdit> =
                serde_json::from_value::<Option<Vec<TextEdit>>>(resp4.response_result.unwrap())
                    .unwrap()
                    .unwrap();
            let lines4: Vec<&str> = edits4[0].new_text.lines().collect();
            assert_eq!(lines4[1], "    [# a {step1 click}]");
        }

        #[test]
        fn test_lsp_formatting_unchanged_and_syntax_error_return_none() {
            let mut server = Server::new_dummy();

            let clean_uri: Uri = "file:///clean.lam".parse().unwrap();
            open_doc(&mut server, &clean_uri, 1, "猫猫\n${+ 1 2}\n");
            let resp = server.request(format_req(1, &clean_uri, 4));
            let edits: Option<Vec<TextEdit>> =
                serde_json::from_value(resp.response_result.unwrap()).unwrap();
            assert_eq!(edits, None);

            let broken_uri: Uri = "file:///broken.lam".parse().unwrap();
            open_doc(&mut server, &broken_uri, 1, "${+ 1");
            let resp = server.request(format_req(2, &broken_uri, 4));
            let edits: Option<Vec<TextEdit>> =
                serde_json::from_value(resp.response_result.unwrap()).unwrap();
            assert_eq!(edits, None);
        }

        #[test]
        fn test_lsp_formatting_error_responses() {
            let mut server = Server::new_dummy();
            let uri: Uri = "file:///missing.lam".parse().unwrap();

            // Unopened document -> InvalidRequest
            let resp = server.request(format_req(1, &uri, 4));
            assert_eq!(
                resp.response_result.unwrap_err().code,
                ErrorCode::InvalidRequest as i32
            );

            // Closed document -> InvalidRequest
            open_doc(&mut server, &uri, 1, "${+ 1 2}");
            server.notification(Notification::new(
                DidCloseTextDocument::METHOD.into(),
                DidCloseTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                },
            ));
            let resp = server.request(format_req(2, &uri, 4));
            assert_eq!(
                resp.response_result.unwrap_err().code,
                ErrorCode::InvalidRequest as i32
            );

            // Malformed params -> InvalidParams
            let bad_params =
                lsp_server::Request::new(3.into(), Formatting::METHOD.into(), serde_json::json!(1));
            let resp = server.request(bad_params);
            assert_eq!(
                resp.response_result.unwrap_err().code,
                ErrorCode::InvalidParams as i32
            );

            // Unsupported method -> MethodNotFound
            let unknown = lsp_server::Request::new(
                4.into(),
                "textDocument/unknown".into(),
                serde_json::Value::Null,
            );
            let resp = server.request(unknown);
            assert_eq!(
                resp.response_result.unwrap_err().code,
                ErrorCode::MethodNotFound as i32
            );
        }
    }
}
