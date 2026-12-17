//! File data is keyed by node identity. A directory entry and each independent
//! open retain the node. All transitions use the same lock as the namespace.
use super::{Store, Writable, MAX_WRITABLE_FILE, MAX_WRITABLE_TOTAL};

#[derive(Debug)]
pub(super) struct File {
    pub(super) bytes: Vec<u8>,
    pub(super) name: Vec<u8>,
    pub(super) linked: bool,
    pub(super) permissions: u32,
    opens: usize,
}

impl Store {
    pub(super) fn insert(&mut self, name: Vec<u8>, bytes: Vec<u8>) -> Result<(), u32> {
        if self.directory(&name) {
            return Err(21);
        }
        // Reinitializing a named regular file, like truncating it, preserves
        // the file identity observed by existing descriptors.
        if let Some(id) = self.files.get(&name) {
            let file = self.nodes.get_mut(id).ok_or(5_u32)?;
            let total = self.total - file.bytes.len() + bytes.len();
            if total > MAX_WRITABLE_TOTAL {
                return Err(28);
            }
            self.total = total;
            file.bytes = bytes;
            return Ok(());
        }
        if self.total + bytes.len() > MAX_WRITABLE_TOTAL {
            return Err(28);
        }
        self.next = self.next.checked_add(1).ok_or(28_u32)?;
        self.total += bytes.len();
        self.files.insert(name.clone(), self.next);
        self.nodes.insert(
            self.next,
            File {
                bytes,
                name,
                linked: true,
                permissions: Writable::DEFAULT_FILE_PERMISSIONS,
                opens: 0,
            },
        );
        Ok(())
    }

    pub(super) fn resize(&mut self, id: u64, length: usize) -> Result<&mut Vec<u8>, u32> {
        let file = self.nodes.get_mut(&id).ok_or(5_u32)?;
        if length > MAX_WRITABLE_FILE {
            return Err(27);
        }
        let total = self.total - file.bytes.len() + length;
        if total > MAX_WRITABLE_TOTAL {
            return Err(28);
        }
        file.bytes
            .try_reserve(length.saturating_sub(file.bytes.len()))
            .map_err(|_| 12_u32)?;
        file.bytes.resize(length, 0);
        self.total = total;
        Ok(&mut file.bytes)
    }

    pub(super) fn write(&mut self, id: u64, offset: usize, data: &[u8]) -> Result<(), u32> {
        let end = offset.checked_add(data.len()).ok_or(27_u32)?;
        let length = self.nodes.get(&id).ok_or(5_u32)?.bytes.len();
        if data.is_empty() {
            return Ok(());
        }
        let bytes = self.resize(id, length.max(end))?;
        bytes[offset..end].copy_from_slice(data);
        Ok(())
    }

    pub(super) fn detach(&mut self, id: u64) {
        let file = self.nodes.get_mut(&id).expect("directory entry has a node");
        file.linked = false;
        self.reclaim(id);
    }

    fn reclaim(&mut self, id: u64) {
        if self
            .nodes
            .get(&id)
            .is_some_and(|v| !v.linked && v.opens == 0)
        {
            self.total -= self.nodes.remove(&id).unwrap().bytes.len();
        }
    }
}

/// One independent open. Duplicating the descriptor shares this handle.
pub(crate) struct Handle {
    root: Writable,
    id: u64,
    original: Vec<u8>,
}

impl Handle {
    pub(crate) fn open(root: Writable, path: Vec<u8>) -> Result<Self, u32> {
        let name = root.name(&path).ok_or(2_u32)?;
        let mut store = root.store.lock().map_err(|_| 5_u32)?;
        let id = store.lookup(name)?;
        let node = store.nodes.get_mut(&id).ok_or(5_u32)?;
        node.opens = node.opens.checked_add(1).ok_or(24_u32)?;
        drop(store);
        Ok(Self {
            root,
            id,
            original: path,
        })
    }
    pub(crate) fn original_path(&self) -> Option<&[u8]> {
        let store = self.root.store.lock().ok()?;
        (store.files.get(self.root.name(&self.original)?) == Some(&self.id))
            .then_some(self.original.as_slice())
    }
    pub(crate) fn path(&self) -> Option<Vec<u8>> {
        let store = self.root.store.lock().ok()?;
        let file = store.nodes.get(&self.id)?;
        let mut result = self.root.root.clone();
        result.push(b'/');
        result.extend_from_slice(&file.name);
        if !file.linked {
            result.extend_from_slice(b" (deleted)");
        }
        Some(result)
    }
    pub(crate) fn read(&self, offset: u64) -> Option<Vec<u8>> {
        let store = self.root.store.lock().ok()?;
        let bytes = &store.nodes.get(&self.id)?.bytes;
        Some(bytes[offset.min(bytes.len() as u64) as usize..].to_vec())
    }
    pub(crate) fn metadata(&self) -> Option<(usize, u32)> {
        let store = self.root.store.lock().ok()?;
        let file = store.nodes.get(&self.id)?;
        Some((file.bytes.len(), file.permissions))
    }
    pub(crate) fn write(&self, offset: usize, data: &[u8]) -> Result<(), u32> {
        self.root
            .store
            .lock()
            .map_err(|_| 5_u32)?
            .write(self.id, offset, data)
    }
    pub(crate) fn truncate(&self, length: usize) -> Result<(), u32> {
        self.root
            .store
            .lock()
            .map_err(|_| 5_u32)?
            .resize(self.id, length)?;
        Ok(())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if let Ok(mut store) = self.root.store.lock() {
            let node = store
                .nodes
                .get_mut(&self.id)
                .expect("open handle has a node");
            node.opens -= 1;
            store.reclaim(self.id);
        }
    }
}
