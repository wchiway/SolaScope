use solascope_config::Config;
use solascope_core::{
    hash_bytes, ContextLimitKind, ContextOverflow, ContextRequest, ContextStopReason, Error,
};
use solascope_engine::Engine;
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use tokio_util::sync::CancellationToken;

fn fixture(bytes: impl AsRef<[u8]>) -> (TempDir, Config) {
    let root = tempdir().unwrap();
    fs::write(root.path().join("source.rs"), bytes).unwrap();
    let config = Config::default_for_root(root.path()).unwrap();
    (root, config)
}

fn range(start: usize, end: usize) -> ContextRequest {
    ContextRequest {
        path: "source.rs".into(),
        start_line: Some(start),
        end_line: Some(end),
        ..Default::default()
    }
}

#[test]
fn reads_more_than_200_lines_without_an_index_or_index_size_permission() {
    let text = "let x = 1;\n".repeat(500);
    let (root, mut config) = fixture(&text);
    config.project.max_file_size = 8;
    assert!(solascope_scanner::read_file(&config, "source.rs").is_err());
    let response = Engine::new(config).unwrap().context(range(1, 500)).unwrap();
    assert_eq!(response.lines.len(), 500);
    assert!(response.complete);
    assert_eq!(response.stop_reason, None);
    assert_eq!(response.next_start_line, None);
    assert_eq!(response.source_revision, hash_bytes(text.as_bytes()));
    assert!(!root.path().join(".solascope").exists());
}

#[test]
fn byte_pages_are_exactly_bounded_and_continue_without_gaps() {
    let text = (0..250)
        .map(|index| format!("let x{index} = \"中文\\\\\";\t\x0c\r\n"))
        .collect::<String>();
    let (_root, config) = fixture(&text);
    let engine = Engine::new(config).unwrap();
    let mut start = 1;
    let mut revision = None;
    let mut received = Vec::new();
    loop {
        let mut request = range(start, 250);
        request.max_bytes = Some(650);
        request.overflow = Some(ContextOverflow::Paginate);
        request.expected_revision = revision.clone();
        let response = engine.context(request).unwrap();
        assert!(serde_json::to_vec(&response).unwrap().len() <= 650);
        assert_eq!(response.start_line, start);
        assert!(!response.lines.is_empty());
        assert_eq!(response.requested_end_line, 250);
        revision = Some(response.source_revision.clone());
        received.extend(response.lines.into_iter().map(|line| line.line));
        if response.complete {
            assert_eq!(response.next_start_line, None);
            break;
        }
        assert_eq!(
            response.stop_reason,
            Some(ContextStopReason::ResponseBudget)
        );
        start = response.next_start_line.unwrap();
        assert_eq!(start, response.end_line + 1);
    }
    assert_eq!(received, (1..=250).collect::<Vec<_>>());
    assert_eq!(revision.unwrap(), hash_bytes(text.as_bytes()));
}

#[test]
fn default_overflow_is_error_and_line_limit_is_optional_and_configurable() {
    let (_root, mut config) = fixture("x\n".repeat(20));
    let engine = Engine::new(config.clone()).unwrap();
    let mut request = range(1, 20);
    request.max_lines = Some(3);
    assert!(matches!(
        engine.context(request.clone()),
        Err(Error::ContextLimit {
            kind: ContextLimitKind::ResponseBudget,
            ..
        })
    ));
    request.overflow = Some(ContextOverflow::Paginate);
    let page = engine.context(request).unwrap();
    assert_eq!(page.lines.len(), 3);
    assert_eq!(page.stop_reason, Some(ContextStopReason::LineBudget));
    config.context.max_lines = Some(2);
    config.context.overflow = "paginate".into();
    let configured = Engine::new(config).unwrap();
    assert_eq!(configured.context(range(1, 20)).unwrap().lines.len(), 2);
    let mut excessive = range(1, 20);
    excessive.max_lines = Some(3);
    assert!(configured.context(excessive).is_err());
}

#[test]
fn caller_can_increase_the_budget_but_not_exceed_server_policy() {
    let (_root, mut config) = fixture("longer source line\n".repeat(300));
    config.context.default_max_bytes = 400;
    config.context.max_response_bytes = 32768;
    let engine = Engine::new(config).unwrap();
    assert!(engine.context(range(1, 300)).is_err());
    let mut request = range(1, 300);
    request.max_bytes = Some(32768);
    assert_eq!(engine.context(request.clone()).unwrap().lines.len(), 300);
    request.max_bytes = Some(32769);
    let error = engine.context(request).unwrap_err();
    assert_eq!(error.reason(), Some("response_budget"));
    assert!(error.to_string().contains("32768"));
}

#[test]
fn a_single_oversized_line_or_tiny_metadata_budget_never_returns_an_empty_page() {
    for bytes in ["a".repeat(100_000), "x\n".into()] {
        let (_root, config) = fixture(bytes);
        let engine = Engine::new(config).unwrap();
        let mut request = range(1, 1);
        request.max_bytes = Some(20);
        request.overflow = Some(ContextOverflow::Paginate);
        assert_eq!(
            engine.context(request).unwrap_err().reason(),
            Some("line_exceeds_budget")
        );
    }
}

#[test]
fn full_page_fits_at_its_exact_compact_json_size() {
    let (_root, config) = fixture("a\n\nquote: \"\\\t中文\n");
    let engine = Engine::new(config).unwrap();
    let response = engine.context(range(1, 3)).unwrap();
    let exact = serde_json::to_vec(&response).unwrap().len();
    let mut request = range(1, 3);
    request.max_bytes = Some(exact);
    assert!(engine.context(request.clone()).unwrap().complete);
    request.max_bytes = Some(exact - 1);
    assert!(engine.context(request).is_err());
}

#[test]
fn crlf_terminators_do_not_consume_response_budget_even_across_blocks() {
    for text in [
        "\r\n".repeat(260),
        format!("{}\r\n{}", "a".repeat(8191), "\r\n".repeat(260)),
    ] {
        let (_root, config) = fixture(&text);
        let engine = Engine::new(config).unwrap();
        let end = text.lines().count();
        let response = engine.context(range(1, end)).unwrap();
        let exact = serde_json::to_vec(&response).unwrap().len();
        let mut request = range(1, end);
        request.max_bytes = Some(exact);
        assert!(engine.context(request.clone()).unwrap().complete);
        request.overflow = Some(ContextOverflow::Paginate);
        assert!(engine.context(request).unwrap().complete);
    }
}

#[test]
fn revision_changes_reject_continuation_even_with_the_same_file_length() {
    let (root, config) = fixture("first\nother\n");
    let engine = Engine::new(config).unwrap();
    let mut request = range(1, 2);
    request.max_lines = Some(1);
    request.overflow = Some(ContextOverflow::Paginate);
    let first = engine.context(request.clone()).unwrap();
    fs::write(root.path().join("source.rs"), "FIRST\nother\n").unwrap();
    request.start_line = first.next_start_line;
    request.expected_revision = Some(first.source_revision);
    assert!(matches!(
        engine.context(request),
        Err(Error::SourceChanged(_))
    ));
}

#[test]
fn eof_crlf_and_long_skipped_lines_preserve_line_numbers() {
    let text = format!("{}\r\n中文\r\nlast", "a".repeat(20_000));
    let (_root, config) = fixture(text);
    let engine = Engine::new(config).unwrap();
    let response = engine.context(range(2, 3)).unwrap();
    assert_eq!(response.lines[0].text, "中文");
    assert_eq!(response.lines[1].text, "last");
    let centered = engine
        .context(ContextRequest {
            path: "source.rs".into(),
            line: Some(3),
            before: 0,
            after: 1000,
            ..Default::default()
        })
        .unwrap();
    assert_eq!((centered.start_line, centered.end_line), (3, 3));
    assert!(engine.context(range(1, 4)).is_err());
}

#[test]
fn streamed_line_splitting_matches_rust_lines_including_bare_cr() {
    for text in [
        "\n",
        "\r",
        "\r\n",
        "a\r",
        "a\r\nb",
        "a\n\n",
        "中文\r\n\r\nx",
    ] {
        let (_root, config) = fixture(text);
        let expected = text.lines().collect::<Vec<_>>();
        let response = Engine::new(config)
            .unwrap()
            .context(range(1, expected.len()))
            .unwrap();
        let actual = response
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{text:?}");
    }
}

#[test]
fn full_file_validation_catches_hidden_binary_invalid_utf8_and_private_keys() {
    let private = format!("safe\n-----BEGIN {}PRIVATE KEY-----\n", "X".repeat(8170));
    let mut invalid_utf8 = b"safe\n".to_vec();
    invalid_utf8.extend(vec![b'a'; 8185]);
    invalid_utf8.extend([0xf0, 0x9f]);
    for bytes in [
        private.into_bytes(),
        invalid_utf8,
        b"safe\n\0secret".to_vec(),
        b"safe\n\x01".to_vec(),
    ] {
        let (_root, config) = fixture(bytes);
        assert!(matches!(
            Engine::new(config).unwrap().context(range(1, 1)),
            Err(Error::Privacy(_))
        ));
    }
}

#[test]
fn valid_multibyte_utf8_crossing_read_blocks_is_preserved() {
    let text = format!("{}中文\nlast\n", "a".repeat(8191));
    let (_root, config) = fixture(&text);
    let response = Engine::new(config).unwrap().context(range(1, 2)).unwrap();
    assert_eq!(response.lines[0].text, format!("{}中文", "a".repeat(8191)));
    assert_eq!(response.source_revision, hash_bytes(text.as_bytes()));
}

#[test]
fn empty_lines_are_bounded_by_json_overhead_not_just_source_bytes() {
    let (_root, config) = fixture("\n".repeat(100_000));
    let engine = Engine::new(config).unwrap();
    let mut request = range(1, 100_000);
    request.max_bytes = Some(500);
    request.overflow = Some(ContextOverflow::Paginate);
    let page = engine.context(request).unwrap();
    assert!(page.lines.len() < 20);
    assert!(serde_json::to_vec(&page).unwrap().len() <= 500);
    assert!(page.next_start_line.is_some());
}

#[test]
fn scan_budget_is_distinct_from_response_and_index_budgets() {
    let (_root, mut config) = fixture("x\n".repeat(100));
    config.context.max_scan_bytes = 100;
    assert_eq!(
        Engine::new(config)
            .unwrap()
            .context(range(1, 1))
            .unwrap_err()
            .reason(),
        Some("scan_budget")
    );
}

#[test]
fn malformed_ranges_and_arithmetic_overflow_are_rejected() {
    let (_root, config) = fixture("x\n");
    let engine = Engine::new(config).unwrap();
    for request in [
        range(0, 1),
        range(2, 1),
        ContextRequest {
            path: "source.rs".into(),
            start_line: Some(1),
            ..Default::default()
        },
        ContextRequest {
            path: "source.rs".into(),
            line: Some(1),
            after: usize::MAX,
            ..Default::default()
        },
        ContextRequest {
            path: "source.rs".into(),
            max_bytes: Some(0),
            ..Default::default()
        },
        ContextRequest {
            path: "source.rs".into(),
            expected_revision: Some("wrong".into()),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            engine.context(request),
            Err(Error::InvalidInput(_))
        ));
    }
    let (_root, empty) = fixture("");
    assert!(Engine::new(empty).unwrap().context(range(1, 1)).is_err());
}

#[test]
fn scanner_checks_cooperative_cancellation_timeout_and_source_mutation() {
    let (root, mut config) = fixture("x\n".repeat(10_000));
    let options = || solascope_scanner::ContextReadOptions {
        start_line: 1,
        end_line: 1,
        max_bytes: 1024,
        max_lines: None,
        expected_revision: None,
    };
    let calls = AtomicUsize::new(0);
    let error = solascope_scanner::read_context(&config, "source.rs", options(), || {
        calls.fetch_add(1, Ordering::Relaxed) >= 5
    })
    .unwrap_err();
    assert!(matches!(error, Error::Cancelled));
    config.context.read_timeout_ms = 1;
    let error = solascope_scanner::read_context(&config, "source.rs", options(), || {
        std::thread::sleep(Duration::from_millis(2));
        false
    })
    .unwrap_err();
    assert_eq!(error.reason(), Some("read_timeout"));
    config.context.read_timeout_ms = 3000;
    let calls = AtomicUsize::new(0);
    let error = solascope_scanner::read_context(&config, "source.rs", options(), || {
        if calls.fetch_add(1, Ordering::Relaxed) == 3 {
            fs::write(root.path().join("source.rs"), "changed\n").unwrap();
        }
        false
    })
    .unwrap_err();
    assert!(matches!(error, Error::SourceChanged(_)));
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(matches!(
        Engine::new(config)
            .unwrap()
            .context_with_cancel(range(1, 1), cancel),
        Err(Error::Cancelled)
    ));
}
