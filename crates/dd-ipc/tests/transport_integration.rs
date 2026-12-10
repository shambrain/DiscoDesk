//! Integration tests for the local IPC transport.
//!
//! These tests drive a **real** local endpoint (a Windows named pipe, or a
//! Unix domain socket) and exercise the full stack: frame encode → transport
//! → frame decode → envelope validation → response.
//!
//! They are deterministic and use no network, no sleeps and no external
//! processes. Each test binds its own uniquely named endpoint so that tests
//! can run in parallel without colliding.
//!
//! The transport API has no timeout parameter: `recv_frame` blocks until a
//! complete frame arrives or the peer closes the connection. Every test below
//! therefore pairs the client with a server thread that is guaranteed to
//! reply, so a deadlock fails the test rather than hanging the suite.

use std::sync::{Arc, Mutex};
use std::thread;

use dd_ipc::protocol::{
    Command, PROTOCOL_VERSION, RequestEnvelope, ResponseEnvelope, SetVibePresetPayload,
};
use dd_ipc::transport::{connect, listener};
use dd_ipc::{ErrorCode, Frame, IpcError, MAX_FRAME_BYTES};

/// Builds a unique endpoint path for one test.
///
/// The path embeds the test name and the process id so that concurrent test
/// binaries and repeated runs never collide.
fn unique_endpoint(label: &str) -> String {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    #[cfg(windows)]
    {
        // The pipe name must be a valid Win32 object name. `dd-ipc-test-<pid>-<nanos>-<label>`
        // contains only characters that are legal in a pipe name.
        format!(r"\\.\pipe\dd-ipc-test-{pid}-{nanos}-{label}")
    }
    #[cfg(unix)]
    {
        let dir = std::env::temp_dir();
        dir.join(format!("dd-ipc-test-{pid}-{nanos}-{label}.sock"))
            .to_string_lossy()
            .into_owned()
    }
}

/// Binds a listener and serves exactly one connection on a background thread.
///
/// The listener is bound **before** the thread is spawned, so the pipe
/// instance exists by the time the client connects. This removes the race
/// between "the server has started" and "the client tries to open the pipe".
///
/// The server reads one frame and replies with `reply`.
fn serve_one_frame(endpoint: &str, reply: Frame) -> thread::JoinHandle<()> {
    let mut server = listener(endpoint).expect("the listener should bind");

    thread::spawn(move || {
        let mut connection = server.accept().expect("a client should connect");
        let _request = connection.recv_frame().expect("a frame should be received");
        connection
            .send_frame(&reply)
            .expect("the reply frame should be sent");
        // Dropping the connection closes it for the client.
        drop(connection);
    })
}

/// Sends a request envelope and returns the decoded response envelope.
fn request_over_the_wire(endpoint: &str, request: &RequestEnvelope) -> ResponseEnvelope {
    let mut client = connect(endpoint).expect("the client should connect");
    let payload = serde_json::to_vec(request).expect("the request should serialize");
    client
        .send_frame(&Frame {
            version: PROTOCOL_VERSION,
            payload,
        })
        .expect("the request frame should be sent");
    let response = client
        .recv_frame()
        .expect("a response frame should be received");
    serde_json::from_slice(&response.payload).expect("the response should deserialize")
}

#[test]
fn a_request_and_a_response_round_trip_over_a_real_endpoint() {
    let endpoint = unique_endpoint("round-trip");

    let request = RequestEnvelope::new(42, Command::GetEngineStatus);
    let reply_payload = serde_json::to_vec(&ResponseEnvelope::ok(
        42,
        Some(serde_json::json!({ "state": "IdleReady" })),
    ))
    .expect("the reply should serialize");

    let server = serve_one_frame(
        &endpoint,
        Frame {
            version: PROTOCOL_VERSION,
            payload: reply_payload,
        },
    );

    let response = request_over_the_wire(&endpoint, &request);

    server.join().expect("the server thread should not panic");

    assert!(response.is_ok(), "the response should be successful");
    assert_eq!(response.request_id, 42, "the request id must be echoed");
    assert_eq!(response.version, PROTOCOL_VERSION);
    assert_eq!(
        response.result,
        Some(serde_json::json!({ "state": "IdleReady" })),
        "the result body must survive the round trip"
    );
}

#[test]
fn a_large_but_legal_payload_round_trips() {
    let endpoint = unique_endpoint("large-payload");

    // A payload well below the 1 MiB limit but large enough to span several
    // pipe reads and prove the framing handles multi-read messages.
    let body = "x".repeat(64 * 1024);
    let reply_payload = serde_json::to_vec(&ResponseEnvelope::ok(
        7,
        Some(serde_json::json!({ "body": body })),
    ))
    .expect("the reply should serialize");

    let server = serve_one_frame(
        &endpoint,
        Frame {
            version: PROTOCOL_VERSION,
            payload: reply_payload,
        },
    );

    let response = request_over_the_wire(
        &endpoint,
        &RequestEnvelope::new(7, Command::GetEngineStatus),
    );

    server.join().expect("the server thread should not panic");

    assert!(response.is_ok());
    let result = response.result.expect("a result body");
    assert_eq!(
        result.get("body").and_then(serde_json::Value::as_str),
        Some(body.as_str()),
        "a large payload must survive the round trip byte for byte"
    );
}

#[test]
fn an_oversized_frame_is_rejected_without_allocating_it() {
    // A frame header that claims a payload far above the limit, followed by
    // nothing. The decoder must reject it on the declared length alone.
    let mut header = Vec::new();
    header.extend_from_slice(&dd_ipc::frame::FRAME_MAGIC);
    header.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    header.extend_from_slice(&u32::MAX.to_le_bytes());

    let error = dd_ipc::frame::decode(&header, PROTOCOL_VERSION)
        .expect_err("an oversized frame must be rejected");

    assert_eq!(
        error.code(),
        ErrorCode::FrameTooLarge,
        "the oversized frame must be reported as FrameTooLarge"
    );
    match error {
        IpcError::FrameTooLarge { declared, limit } => {
            assert_eq!(declared, u32::MAX as usize);
            assert_eq!(limit, MAX_FRAME_BYTES);
        }
        other => panic!("expected FrameTooLarge, got {other:?}"),
    }
}

#[test]
fn a_mismatched_protocol_version_is_reported_as_such() {
    let endpoint = unique_endpoint("version-mismatch");

    // The server replies with a frame that claims a different protocol
    // version. The client must reject it rather than misinterpret the bytes.
    let server = serve_one_frame(
        &endpoint,
        Frame {
            version: PROTOCOL_VERSION + 1,
            payload: Vec::new(),
        },
    );

    let mut client = connect(&endpoint).expect("the client should connect");
    client
        .send_frame(&Frame {
            version: PROTOCOL_VERSION,
            payload: Vec::new(),
        })
        .expect("the request frame should be sent");

    let error = client
        .recv_frame()
        .expect_err("a version mismatch must be rejected");

    server.join().expect("the server thread should not panic");

    assert_eq!(
        error.code(),
        ErrorCode::ProtocolVersionMismatch,
        "the version mismatch must be reported as ProtocolVersionMismatch"
    );
}

#[test]
fn an_unknown_command_is_rejected_by_envelope_validation() {
    let request = RequestEnvelope {
        version: PROTOCOL_VERSION,
        request_id: 1,
        command: "NoSuchCommand".to_owned(),
        payload: None,
    };

    let error = request
        .validate()
        .expect_err("an unknown command must be rejected");
    assert_eq!(error.code(), ErrorCode::UnknownCommand);
}

#[test]
fn a_payload_that_fails_validation_is_rejected() {
    let request = RequestEnvelope {
        version: PROTOCOL_VERSION,
        request_id: 1,
        command: Command::SetVibePreset.name().to_owned(),
        payload: Some(serde_json::json!({ "preset_id": "" })),
    };

    let error = request
        .validate()
        .expect_err("an empty preset id must be rejected");
    assert_eq!(error.code(), ErrorCode::InvalidArgument);
}

#[test]
fn a_valid_set_vibe_preset_payload_is_accepted() {
    let payload = SetVibePresetPayload {
        preset_id: "soft-pulse".to_owned(),
    };
    payload
        .validate()
        .expect("a valid preset id must be accepted");

    let request = RequestEnvelope {
        version: PROTOCOL_VERSION,
        request_id: 1,
        command: Command::SetVibePreset.name().to_owned(),
        payload: Some(serde_json::json!({ "preset_id": "soft-pulse" })),
    };

    assert_eq!(
        request.validate().expect("the envelope should validate"),
        Command::SetVibePreset
    );
}

#[test]
fn the_endpoint_path_is_reported_by_both_ends() {
    let endpoint = unique_endpoint("path");

    let reported = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&reported);

    // Bind before spawning so that the pipe instance exists when the client
    // connects.
    let mut server = listener(&endpoint).expect("the listener should bind");

    let server_thread = thread::spawn(move || {
        let connection = server.accept().expect("a client should connect");
        let client_path = connection.endpoint_path().to_owned();
        *sink.lock().expect("the lock should not be poisoned") = client_path;
    });

    let client = connect(&endpoint).expect("the client should connect");
    let client_path = client.endpoint_path().to_owned();

    server_thread
        .join()
        .expect("the server thread should not panic");

    assert!(
        !client_path.is_empty(),
        "the client must report a non-empty endpoint path"
    );
    assert_eq!(
        client_path,
        reported
            .lock()
            .expect("the lock should not be poisoned")
            .clone(),
        "both ends must agree on the endpoint path"
    );
}
