use super::{rank::cosine, Arc, BTreeMap, Coverage, Digest, DiskCache, File, Index, Sha256};
use crate::SemanticEmbedder;
use std::time::Duration;

type Vectors = Vec<Vec<f32>>;
type Key = [u8; 32];
const BATCH: usize = 16;
const WAIT: Duration = Duration::from_secs(45);
const INVALID: &str = "Invalid local embeddings";
const CANCELLED: &str = "Search cancelled";

#[derive(Default)]
pub struct SemanticIndex {
    files: BTreeMap<String, (Key, Arc<Vectors>)>,
}

fn decode(bytes: Vec<u8>, count: usize, width: usize) -> Option<Vectors> {
    if bytes.len() != count * width * 4 {
        return None;
    }
    Some(
        bytes
            .chunks_exact(width * 4)
            .map(|row| {
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_le_bytes)
                    .collect()
            })
            .collect(),
    )
}

fn save(disk: &DiskCache, path: &str, key: &Key, rows: &Vectors, scan: &mut Coverage) {
    let data = rows
        .iter()
        .flatten()
        .flat_map(|f| f.to_le_bytes())
        .collect::<Vec<_>>();
    if disk.save(path, "vectors", key, &data).is_err() {
        scan.cache_error();
    }
}

struct Missing<'a> {
    path: &'a str,
    key: Key,
    file: &'a File,
}

struct Query<'a> {
    model: &'a dyn SemanticEmbedder,
    vector: Vec<f32>,
    disk: Option<&'a DiskCache>,
    total: usize,
    scan: &'a mut Coverage,
}

impl Query<'_> {
    async fn generate(
        &mut self,
        pending: &[Missing<'_>],
        cache: &mut SemanticIndex,
        progress: &mut impl FnMut(usize, usize) -> bool,
    ) -> Result<(), String> {
        let documents = pending
            .iter()
            .flat_map(|f| f.file.declarations.iter())
            .map(|item| {
                format!(
                    "{} {} {} {}",
                    item.site.path, item.site.kind, item.site.name, item.summary
                )
            })
            .collect::<Vec<_>>();
        let mut rows = Vec::with_capacity(documents.len());
        for batch in documents.chunks(BATCH) {
            if !progress(self.scan.vectors, self.total) {
                return Err(CANCELLED.into());
            }
            let vectors = tokio::time::timeout(WAIT, self.model.embed_batch(batch))
                .await
                .map_err(|_| "Local embedding batch timed out")?
                .map_err(|_| "Local embedding request failed")?;
            if vectors.len() != batch.len()
                || vectors.iter().any(|v| cosine(&self.vector, v).is_none())
            {
                return Err(INVALID.into());
            }
            self.scan.vectors += vectors.len();
            rows.extend(vectors);
        }
        let mut rows = rows.into_iter();
        for f in pending {
            let vectors = rows.by_ref().take(f.file.declarations.len()).collect();
            if let Some(disk) = self.disk {
                save(disk, f.path, &f.key, &vectors, self.scan);
            }
            cache
                .files
                .insert(f.path.to_owned(), (f.key, Arc::new(vectors)));
        }
        Ok(())
    }
    fn reuse(&mut self, cache: &mut SemanticIndex, item: &Missing<'_>) -> bool {
        let Missing { path, key, file } = *item;
        let count = file.declarations.len();
        if let Some((_, vectors)) = cache.files.get(path).filter(|(id, _)| *id == key) {
            if let Some(disk) = self.disk {
                if disk.header(path, "vectors", &key).is_none() {
                    save(disk, path, &key, vectors, self.scan);
                }
            }
        } else {
            let Some(bytes) = self.disk.and_then(|d| d.load(path, "vectors", &key)) else {
                return false;
            };
            let Some(rows) = decode(bytes, count, self.vector.len()) else {
                return false;
            };
            if rows.iter().any(|v| cosine(&self.vector, v).is_none()) {
                return false;
            }
            cache.files.insert(path.to_owned(), (key, Arc::new(rows)));
        }
        self.scan.vectors += count;
        self.scan.vector_reused += count;
        true
    }
    async fn score(
        &mut self,
        index: &Index,
        cache: &mut SemanticIndex,
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Vec<f32>, String> {
        cache.files.retain(|p, _| index.cache.contains_key(p));
        let mut pending = Vec::new();
        let mut count = 0;
        for (path, (digest, file)) in &index.cache {
            if !progress(self.scan.vectors, self.total) {
                return Err(CANCELLED.into());
            }
            let mut hash = Sha256::new();
            hash.update(self.model.space_id());
            hash.update((self.vector.len() as u64).to_le_bytes());
            hash.update(digest);
            hash.update(path.as_bytes());
            let item = Missing {
                path,
                key: hash.finalize().into(),
                file,
            };
            if self.reuse(cache, &item) {
                continue;
            }
            count += file.declarations.len();
            pending.push(item);
            if count >= BATCH {
                self.generate(&pending, cache, &mut progress).await?;
                pending.clear();
                count = 0;
            }
        }
        self.generate(&pending, cache, &mut progress).await?;
        if !progress(self.total, self.total) {
            return Err(CANCELLED.into());
        }
        cache
            .files
            .values()
            .flat_map(|(_, rows)| rows.iter())
            .map(|v| cosine(&self.vector, v).ok_or_else(|| INVALID.to_string()))
            .collect()
    }
}

impl SemanticIndex {
    pub async fn similarities(
        &mut self,
        index: &Index,
        text: &str,
        model: &dyn SemanticEmbedder,
        disk: Option<&DiskCache>,
        scan: &mut Coverage,
        progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Vec<f32>, String> {
        let total = index.symbols().count();
        if total == 0 {
            return Ok(Vec::new());
        }
        let vector = tokio::time::timeout(WAIT, model.embed_query(text))
            .await
            .map_err(|_| "Local embedding query timed out")?
            .map_err(|_| "Local model unavailable")?;
        if cosine(&vector, &vector).is_none() {
            return Err(INVALID.into());
        }
        if vector.len().saturating_mul(total) > 96 * 1024 * 1024 {
            return Err("Narrow the folder to fit the local vector index in memory".into());
        }
        scan.vectors = 0;
        scan.vector_reused = 0;
        Query {
            model,
            vector,
            disk,
            total,
            scan,
        }
        .score(index, self, progress)
        .await
    }
}
