use crossbeam_channel::Sender;
use lamlet::source::SourceFile;
use lamlet::{NativeRegistry, Options, Prelude};
use lsp_server::{ErrorCode, Message, Notification, Request, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
    Notification as LspNotification, PublishDiagnostics,
};
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    PublishDiagnosticsParams, ServerCapabilities, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions, Uri,
};
use std::collections::HashMap;
use std::rc::Rc;

use crate::server::helper::diagnostics;

pub fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                ..Default::default()
            },
        )),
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
    pub fn request(&mut self, request: Request) -> Response {
        Response::new_err(
            request.id,
            ErrorCode::MethodNotFound as i32,
            format!("`{}` is not supported", request.method),
        )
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
}

mod helper {
    use lamlet::source::Span;
    use lamlet::Failure;
    use lsp_types::{Diagnostic, DiagnosticSeverity, Position, Range};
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

    fn range(text: &str, span: Span) -> Range {
        Range {
            start: position(text, span.start as usize),
            end: position(text, span.end as usize),
        }
    }

    #[cfg(test)]
    mod tests {
        use crate::server::Server;

        use super::*;
        use lamlet::source::{DiagKind, Diagnostic as LamDiag, SourceFile, SourceMap};
        use lsp_server::{Message, Notification};
        use lsp_types::{
            notification::{
                DidOpenTextDocument, Notification as LspNotification, PublishDiagnostics,
            },
            DidOpenTextDocumentParams, PublishDiagnosticsParams, Uri,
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
    }
}
