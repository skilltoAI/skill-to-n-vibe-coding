//! Re-export only the active peer manifest. Reads remain demand-driven on both hops.
use super::*;
use std::io::{self, Read};
struct Forward(RemoteOffer);
struct Reader(RemoteFile);
impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0
            .read_blocking(out)
            .map_err(|e| io::Error::other(format!("{e:?}")))
    }
}
impl Provider for Forward {
    fn items(&self) -> Vec<FileEntry> {
        self.0.items().to_vec()
    }
    fn read_dir(&self, path: &[String]) -> Result<Vec<FileEntry>, FileError> {
        if !self.0.is_current() {
            return Err(FileError::Closed);
        }
        self.0.list_blocking(path, false)
    }
    fn open(
        &self,
        path: &[String],
        offset: u64,
    ) -> Result<(Box<dyn Read + Send>, FileEntry), FileError> {
        if !self.0.is_current() {
            return Err(FileError::Closed);
        }
        let (name, dir) = path.split_last().ok_or(FileError::Invalid)?;
        let entries = if dir.is_empty() {
            self.items()
        } else {
            self.read_dir(dir)?
        };
        let item = entries
            .into_iter()
            .find(|i| i.kind == FileKind::File && i.path.as_slice() == std::slice::from_ref(name))
            .ok_or(FileError::NotFound)?;
        if offset > item.size {
            return Err(FileError::Invalid);
        }
        let mut file = self.0.open(path.to_vec(), item.size, item.mtime);
        file.seek(offset);
        Ok((Box::new(Reader(file)), item))
    }
}
impl Files {
    pub fn forward(&self, offer: RemoteOffer) -> Option<u32> {
        if !offer.is_current() || offer.image().is_some() {
            return None;
        }
        self.offer(Arc::new(Forward(offer)))
    }
}
