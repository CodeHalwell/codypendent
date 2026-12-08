//! Bounded, cursor-addressed reads of stored artifacts visible to a run.

use std::str::FromStr;

use codypendent_protocol::{ArtifactId, ProposedAction};
use serde_json::Value;

use super::{decode_byte_page, LoadedArtifact, DEFAULT_PAGE_BYTES, MAX_PAGE_BYTES};

/// The `artifact.read` tool.
pub struct ArtifactRead;

impl ArtifactRead {
    pub const NAME: &'static str = "artifact.read";

    #[must_use]
    pub fn proposed_action() -> ProposedAction {
        ProposedAction::ReadFiles { paths: Vec::new() }
    }

    pub fn render_page(input: ArtifactReadInput, loaded: LoadedArtifact) -> Result<String, String> {
        let page = decode_byte_page(
            &loaded.bytes,
            input.offset,
            loaded.total_bytes,
            input.max_bytes,
        )?;
        let media_type: String = loaded.media_type.chars().take(128).collect();
        let metadata = serde_json::json!({
            "id": input.id,
            "media_type": media_type,
            "total_bytes": loaded.total_bytes,
            "offset": page.offset,
            "next_offset": page.next_offset,
            "eof": page.eof,
            "lossy": page.lossy,
        });
        Ok(format!("{metadata}\n{}", page.content))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtifactReadInput {
    pub id: ArtifactId,
    pub offset: u64,
    pub max_bytes: usize,
}

pub fn parse_artifact_read(args: &Value) -> Result<ArtifactReadInput, String> {
    let raw = args
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("artifact.read requires a non-empty string `id`")?;
    let id = ArtifactId::from_str(raw)
        .map_err(|_| format!("artifact.read: `{raw}` is not a valid artifact id"))?;
    let offset = optional_u64(args, "offset", 0)?;
    let max_bytes = optional_u64(args, "max_bytes", DEFAULT_PAGE_BYTES as u64)?;
    if !(1..=MAX_PAGE_BYTES as u64).contains(&max_bytes) {
        return Err(format!(
            "artifact.read max_bytes must be between 1 and {MAX_PAGE_BYTES}"
        ));
    }
    Ok(ArtifactReadInput {
        id,
        offset,
        max_bytes: max_bytes as usize,
    })
}

fn optional_u64(args: &Value, key: &str, default: u64) -> Result<u64, String> {
    args.get(key).map_or(Ok(default), |value| {
        value
            .as_u64()
            .ok_or_else(|| format!("artifact.read `{key}` must be a non-negative integer"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parser_defaults_and_cursor_validation() {
        let id = ArtifactId::new();
        let parsed = parse_artifact_read(&json!({"id": format!(" {id} ")})).unwrap();
        assert_eq!(
            parsed,
            ArtifactReadInput {
                id,
                offset: 0,
                max_bytes: DEFAULT_PAGE_BYTES
            }
        );
        let parsed =
            parse_artifact_read(&json!({"id": id, "offset": 70_000, "max_bytes": 64})).unwrap();
        assert_eq!((parsed.offset, parsed.max_bytes), (70_000, 64));
        for args in [
            json!({}),
            json!({"id":"invalid"}),
            json!({"id":id,"offset":-1}),
            json!({"id":id,"offset":1.5}),
            json!({"id":id,"max_bytes":0}),
            json!({"id":id,"max_bytes":MAX_PAGE_BYTES+1}),
        ] {
            assert!(parse_artifact_read(&args).is_err());
        }
    }

    #[test]
    fn rendering_exposes_middle_cursor_and_rejects_unbounded_reader() {
        let id = ArtifactId::new();
        let body = format!("{}MIDDLE{}", "a".repeat(80_000), "z".repeat(80_000));
        let input = ArtifactReadInput {
            id,
            offset: 80_000,
            max_bytes: 6,
        };
        let page = ArtifactRead::render_page(
            input,
            LoadedArtifact {
                media_type: "text/plain".into(),
                total_bytes: body.len() as u64,
                bytes: body.as_bytes()[80_000..80_009].to_vec(),
            },
        )
        .unwrap();
        let (metadata, text) = page.split_once('\n').unwrap();
        let metadata: Value = serde_json::from_str(metadata).unwrap();
        assert_eq!(text, "MIDDLE");
        assert_eq!(metadata["next_offset"], 80_006);
        assert_eq!(metadata["eof"], false);
        assert!(ArtifactRead::render_page(
            input,
            LoadedArtifact {
                media_type: "text/plain".into(),
                total_bytes: body.len() as u64,
                bytes: body.into_bytes(),
            }
        )
        .is_err());
    }
}
