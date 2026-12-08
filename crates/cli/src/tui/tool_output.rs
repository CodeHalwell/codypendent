use std::time::Duration;

use anyhow::{bail, ensure, Context};
use base64::Engine as _;
use codypendent_protocol::discovery::RuntimePaths;
use codypendent_protocol::{ArtifactRef, CommandBody, Payload, RunId, SessionId};
use codypendent_tui::state::{
    supports_tool_output_preview, ToolOutputPreviewData, MAX_TOOL_OUTPUT_PREVIEW_BYTES,
};

use super::ReaderSignal;
use crate::connection::Connection;

pub(super) fn spawn(
    paths: RuntimePaths,
    session: SessionId,
    run_id: RunId,
    artifact: ArtifactRef,
    request_id: u64,
    tx: tokio::sync::mpsc::Sender<ReaderSignal>,
) {
    tokio::spawn(async move {
        let result = tokio::time::timeout(Duration::from_secs(10), load(&paths, &artifact))
            .await
            .context("stored output request timed out")
            .and_then(|result| result)
            .map_err(|error| format!("{error:#}"));
        let _ = tx
            .send(ReaderSignal::ToolOutputPreview {
                session,
                run_id,
                artifact,
                request_id,
                result,
            })
            .await;
    });
}

async fn load(
    paths: &RuntimePaths,
    artifact: &ArtifactRef,
) -> anyhow::Result<ToolOutputPreviewData> {
    ensure!(
        supports_tool_output_preview(&artifact.media_type),
        "this output format cannot be previewed"
    );
    let mut connection = Connection::connect(&paths.socket_path).await?;
    connection
        .handshake("codypendent", env!("CARGO_PKG_VERSION"), None)
        .await?;
    let reply = connection
        .send_command(CommandBody::ReadArtifact {
            artifact_id: artifact.id,
            offset: 0,
            limit: MAX_TOOL_OUTPUT_PREVIEW_BYTES as u32,
            expected_sha256: artifact.sha256.clone(),
        })
        .await?;
    decode(artifact, reply.payload)
}

fn decode(artifact: &ArtifactRef, payload: Payload) -> anyhow::Result<ToolOutputPreviewData> {
    let Payload::ArtifactChunk {
        artifact_id,
        offset,
        bytes_base64,
        eof,
        sha256,
    } = payload
    else {
        if let Payload::CommandRejected(error) = payload {
            bail!("{} ({})", error.message, error.code);
        }
        bail!("daemon returned no stored output");
    };
    ensure!(
        artifact_id == artifact.id && offset == 0 && sha256 == artifact.sha256,
        "stored output identity or digest did not match"
    );
    ensure!(
        bytes_base64.len() <= MAX_TOOL_OUTPUT_PREVIEW_BYTES.div_ceil(3) * 4,
        "stored output exceeded the requested size"
    );
    let bytes = base64::engine::general_purpose::STANDARD.decode(bytes_base64)?;
    ensure!(
        bytes.len() <= MAX_TOOL_OUTPUT_PREVIEW_BYTES,
        "stored output exceeded the requested size"
    );
    let expected = artifact
        .byte_length
        .min(MAX_TOOL_OUTPUT_PREVIEW_BYTES as u64);
    ensure!(
        bytes.len() as u64 == expected && eof == (expected == artifact.byte_length),
        "stored output length did not match its reference"
    );
    let text = page_text(&bytes, eof)?.to_owned();
    Ok(ToolOutputPreviewData {
        text,
        truncated: !eof,
    })
}

fn page_text(bytes: &[u8], eof: bool) -> anyhow::Result<&str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(error) if !eof && error.error_len().is_none() => {
            Ok(std::str::from_utf8(&bytes[..error.valid_up_to()])?)
        }
        Err(_) => bail!("stored output is not valid UTF-8 text"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_protocol::{ArtifactId, DataClassification};

    fn artifact(length: u64) -> ArtifactRef {
        ArtifactRef {
            id: ArtifactId::new(),
            media_type: "text/plain".into(),
            byte_length: length,
            sha256: "1".repeat(64),
            sensitivity: DataClassification::Internal,
        }
    }

    fn chunk(artifact: &ArtifactRef, bytes: &[u8], eof: bool) -> Payload {
        Payload::ArtifactChunk {
            artifact_id: artifact.id,
            offset: 0,
            bytes_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            eof,
            sha256: artifact.sha256.clone(),
        }
    }

    #[test]
    fn preview_validates_identity_length_digest_and_encoded_size() {
        let reference = artifact(4);
        assert_eq!(
            decode(&reference, chunk(&reference, b"text", true))
                .unwrap()
                .text,
            "text"
        );
        assert!(decode(&reference, chunk(&artifact(4), b"text", true)).is_err());
        assert!(decode(&reference, chunk(&reference, b"text", false)).is_err());
        assert!(decode(&reference, chunk(&reference, b"short", true)).is_err());
        let mut wrong_hash = reference.clone();
        wrong_hash.sha256 = "2".repeat(64);
        assert!(decode(&reference, chunk(&wrong_hash, b"text", true)).is_err());
        let oversized = artifact(100_000);
        let error = decode(
            &oversized,
            chunk(
                &oversized,
                &vec![b'x'; MAX_TOOL_OUTPUT_PREVIEW_BYTES + 1],
                false,
            ),
        )
        .unwrap_err();
        assert!(error.to_string().contains("requested size"));
        let mut wrong_offset = chunk(&reference, b"text", true);
        if let Payload::ArtifactChunk { offset, .. } = &mut wrong_offset {
            *offset = 1;
        }
        assert!(decode(&reference, wrong_offset).is_err());
    }

    #[test]
    fn preview_keeps_only_the_first_page_and_handles_a_unicode_boundary() {
        let reference = artifact(50_000);
        let mut bytes = vec![b'x'; MAX_TOOL_OUTPUT_PREVIEW_BYTES - 1];
        bytes.push(0xc3);
        let preview = decode(&reference, chunk(&reference, &bytes, false)).unwrap();
        assert!(preview.truncated);
        assert_eq!(preview.text.len(), MAX_TOOL_OUTPUT_PREVIEW_BYTES - 1);
        let binary = artifact(1);
        assert!(decode(&binary, chunk(&binary, &[0xff], true)).is_err());
        let empty = artifact(0);
        assert_eq!(decode(&empty, chunk(&empty, b"", true)).unwrap().text, "");
    }

    #[tokio::test]
    async fn preview_transport_requests_one_authenticated_bounded_chunk() {
        use codypendent_protocol::{
            read_envelope, write_envelope, DaemonInstanceId, Envelope, ServerHello, PROTOCOL_V1,
        };
        let temp = tempfile::tempdir().unwrap();
        let socket = temp.path().join("preview.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let paths = RuntimePaths {
            data_dir: temp.path().into(),
            config_dir: temp.path().join("config"),
            run_dir: temp.path().into(),
            socket_path: socket,
            pid_path: temp.path().join("pid"),
            log_dir: temp.path().join("logs"),
        };
        let reference = artifact(50_000);
        let expected = reference.clone();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let hello = read_envelope(&mut stream).await.unwrap().unwrap();
            assert!(matches!(hello.payload, Payload::ClientHello(_)));
            let reply = Envelope::reply_to(
                &hello,
                Payload::ServerHello(ServerHello {
                    selected_protocol: PROTOCOL_V1,
                    daemon_version: "fixture".into(),
                    daemon_instance: DaemonInstanceId::new(),
                    heartbeat_interval_ms: 1000,
                    resume_token: None,
                    build_id: "fixture".into(),
                }),
            );
            write_envelope(&mut stream, &reply).await.unwrap();
            let request = read_envelope(&mut stream).await.unwrap().unwrap();
            let Payload::Command(command) = &request.payload else {
                panic!("expected artifact command")
            };
            assert!(
                matches!(&command.body, CommandBody::ReadArtifact { artifact_id, offset: 0, limit: 16384, expected_sha256 }
                if *artifact_id == expected.id && expected_sha256 == &expected.sha256)
            );
            let reply = Envelope::reply_to(&request, chunk(&expected, &vec![b'x'; 16384], false));
            write_envelope(&mut stream, &reply).await.unwrap();
        });
        let preview = load(&paths, &reference).await.unwrap();
        assert_eq!(preview.text.len(), 16384);
        assert!(preview.truncated);
        server.await.unwrap();
        let mut binary = reference;
        binary.media_type = "image/png".into();
        assert!(load(&paths, &binary)
            .await
            .unwrap_err()
            .to_string()
            .contains("format"));
    }
}
