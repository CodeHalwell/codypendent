use super::{
    parse, supported, Arc, BTreeSet, Coverage, Digest, DiskCache, File, Index, Sha256, MAX_FILE,
};
use std::time::{Duration, Instant};

const MAX_SOURCE: usize = 128 * 1024 * 1024;
const MAX_SYMBOLS: usize = 150_000;
const MAX_FILES: usize = 16_384;

impl Coverage {
    fn record(&mut self, file: &File) -> bool {
        if self.symbols + self.file_only + file.declarations.len() > MAX_SYMBOLS {
            self.limited = true;
            return false;
        }
        self.syntax_errors += usize::from(file.partial);
        let only = usize::from(
            file.declarations
                .first()
                .is_some_and(|d| d.site.kind == "file"),
        );
        self.file_only += only;
        self.symbols += file.declarations.len() - only;
        self.files += 1;
        true
    }
    pub(super) fn cache_error(&mut self) {
        self.index_note = Some(
            "Some index entries could not be saved. Search is still available in memory.".into(),
        );
    }
}

impl Index {
    fn load(
        &self,
        path: &str,
        source: &str,
        digest: &[u8; 32],
        disk: Option<&DiskCache>,
        scan: &mut Coverage,
    ) -> Option<Arc<File>> {
        let cached = self.cache.get(path).filter(|(hash, _)| hash == digest);
        let parse_key: [u8; 32] = Sha256::new()
            .chain_update(b"parse-v3")
            .chain_update(digest)
            .finalize()
            .into();
        if let Some((_, file)) = cached {
            scan.reused += 1;
            if disk.is_none_or(|d| d.header(path, "parse", &parse_key).is_some()) {
                return Some(file.clone());
            }
        }
        if let Some(file) = disk.and_then(|d| d.restore(path, &parse_key, source)) {
            scan.disk_reused += 1;
            scan.reused += usize::from(cached.is_none());
            return Some(file.into());
        }
        let file = match cached {
            Some((_, file)) => file.clone(),
            None => Arc::new(parse(path, source)?),
        };
        if let Some(disk) = disk {
            if serde_json::to_vec(&*file)
                .ok()
                .and_then(|b| disk.save(path, "parse", &parse_key, &b).ok())
                .is_none()
            {
                scan.cache_error();
            }
        }
        Some(file)
    }

    pub fn refresh(
        &mut self,
        paths: &[String],
        complete: bool,
        read: impl FnMut(&str) -> Option<String>,
    ) -> Coverage {
        self.refresh_with(paths, complete, read, None, |_, _| true)
    }

    pub fn refresh_with(
        &mut self,
        paths: &[String],
        complete: bool,
        mut read: impl FnMut(&str) -> Option<String>,
        disk: Option<&DiskCache>,
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Coverage {
        let before = Instant::now();
        let mut snapshot = Sha256::new();
        snapshot.update([u8::from(complete)]);
        let sources: BTreeSet<_> = paths
            .iter()
            .map(String::as_str)
            .filter(|p| supported(p))
            .collect();
        let mut scan = Coverage {
            candidates: sources.len(),
            limited: !complete,
            ..Default::default()
        };
        let mut next = Self::default();
        let mut bytes = 0;
        for (i, path) in sources.into_iter().enumerate() {
            if !progress(i, scan.candidates)
                || scan.files >= MAX_FILES
                || before.elapsed() > Duration::from_secs(60)
            {
                scan.limited = true;
                break;
            }
            snapshot.update(path.as_bytes());
            snapshot.update([0]);
            let Some(source) = read(path).filter(|s| s.len() <= MAX_FILE && !s.contains('\0'))
            else {
                scan.skipped += 1;
                continue;
            };
            bytes += source.len();
            if bytes > MAX_SOURCE {
                scan.limited = true;
                break;
            }
            let digest = Sha256::digest(source.as_bytes()).into();
            let Some(file) = self.load(path, &source, &digest, disk, &mut scan) else {
                scan.skipped += 1;
                continue;
            };
            if !scan.record(&file) {
                break;
            }
            snapshot.update(digest);
            next.cache.insert(path.to_owned(), (digest, file));
        }
        if !scan.limited {
            progress(scan.candidates, scan.candidates);
        }
        next.complete = !scan.limited;
        snapshot.update([u8::from(scan.limited)]);
        scan.snapshot = hex::encode(snapshot.finalize());
        next.revision = Some(super::framework::Revision::new(scan.snapshot.clone()));
        next.partial_evidence = scan.limited
            || scan.skipped != 0
            || scan.syntax_errors != 0
            || scan.file_only != 0
            || scan.candidates < paths.len();
        *self = next;
        scan
    }
}
