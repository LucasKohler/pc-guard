use pc_guard_core::protocol::IpcRequest;
use pc_guard_ipc::{
    read_ndjson, read_raw_line_with_limit, IpcError, MAX_FRAME_BYTES,
};

#[tokio::test]
async fn rejects_frame_above_limit_without_newline_and_with_late_newline() {
    let limit = 32usize;
    assert_eq!(MAX_FRAME_BYTES, 1024 * 1024);

    let oversized = vec![b'a'; limit + 1];
    let mut reader: &[u8] = &oversized;
    let err = read_raw_line_with_limit(&mut reader, limit)
        .await
        .expect_err("frame sem newline acima do limite deve falhar");
    assert!(
        matches!(err, IpcError::FrameTooLarge { limit: got } if got == limit),
        "erro inesperado: {err:?}"
    );

    let mut with_newline = vec![b'a'; limit + 1];
    with_newline.push(b'\n');
    let mut reader: &[u8] = &with_newline;
    let err = read_raw_line_with_limit(&mut reader, limit)
        .await
        .expect_err("frame com newline depois do limite deve falhar");
    assert!(
        matches!(err, IpcError::FrameTooLarge { limit: got } if got == limit),
        "erro inesperado: {err:?}"
    );

    // No limite exato ainda é aceito.
    let exact = vec![b'a'; limit];
    let mut reader: &[u8] = &exact;
    let line = read_raw_line_with_limit(&mut reader, limit)
        .await
        .expect("limite exato deve ser aceito")
        .expect("linha presente");
    assert_eq!(line.len(), limit);
}

#[tokio::test]
async fn rejects_invalid_utf8_bytes_instead_of_lossy_replacement() {
    let mut raw = Vec::new();
    raw.extend_from_slice(
        br#"{"version":1,"id":"1","command":{"type":"send_test_alert","message":""#,
    );
    raw.extend_from_slice(&[0xFF, 0xFE]);
    raw.extend_from_slice(br#""}}"#);
    raw.push(b'\n');

    let mut reader: &[u8] = &raw;
    let err = read_ndjson::<_, IpcRequest>(&mut reader)
        .await
        .expect_err("UTF-8 inválido deve ser rejeitado");
    assert!(
        matches!(err, IpcError::InvalidUtf8(_)),
        "erro inesperado: {err:?}"
    );
}
