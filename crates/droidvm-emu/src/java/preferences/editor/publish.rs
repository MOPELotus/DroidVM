//! Android 16 SharedPreferencesImpl.java:483–627,672–705,731–885.
//! Single-process guest VFS publication. No host filesystem or fake fsync.
use super::super::{loaded, unsupported, Engine, Entries, Error, Preference, Returned, Snapshot};
use crate::strings;

mod xml;

#[derive(Clone, Debug)]
pub(in crate::java::preferences) struct Write {
    synchronous: bool,
    owner: u64,
    generation: u64,
    bytes: Vec<u8>,
}

fn same(e: &Engine, left: Preference<u64>, right: Preference<u64>) -> Result<bool, Error> {
    Ok(match (left, right) {
        // Float.java:841–844. Float.equals distinguishes the two zeros
        // and considers all NaN encodings equal without changing the stored bits.
        (Preference::FloatBits(x), Preference::FloatBits(y)) => {
            x == y || (f32::from_bits(x).is_nan() && f32::from_bits(y).is_nan())
        }
        (Preference::Int(x), Preference::Int(y)) => x == y,
        (Preference::Long(x), Preference::Long(y)) => x == y,
        (Preference::Boolean(x), Preference::Boolean(y)) => x == y,
        (Preference::StringSet(first), Preference::StringSet(second)) => {
            let contents = |id| {
                super::super::sets::elements(e, id)?
                    .into_iter()
                    .map(|v| strings::contents(e, v))
                    .collect::<Result<std::collections::HashSet<_>, Error>>()
            };
            first == second || contents(first)? == contents(second)?
        }
        (Preference::String(x), Preference::String(y)) => {
            x == y || strings::contents(e, x)? == strings::contents(e, y)?
        }
        _ => false,
    })
}

fn memory(e: &mut Engine, id: u64, synchronous: bool) -> Result<Write, Error> {
    let editor = e
        .java_methods
        .preferences
        .editors
        .get(&id)
        .ok_or_else(|| unsupported("missing editor"))?;
    let owner = editor.owner;
    let old = loaded(e, owner)?;
    let mut changed = editor.clear && !old.values.is_empty();
    let mut next = if editor.clear {
        Entries::new()
    } else {
        old.values.clone()
    };
    for (key, value) in &editor.modified {
        if let Some(value) = value {
            if let Some(previous) = next.get(key) {
                if same(e, *previous, *value)? {
                    continue;
                }
            }
            next.insert(key.clone(), *value);
            changed = true;
        } else {
            changed |= next.remove(key).is_some();
        }
    }
    // Reject unsupported XML before consuming a single staged change.
    let bytes = xml::encode(e, &next)?;
    let generation = old
        .memory
        .checked_add(u64::from(changed))
        .ok_or_else(|| unsupported("generation overflow"))?;
    let store = &mut e.java_methods.preferences;
    let snapshot = store.entries.get_mut(&owner).unwrap();
    snapshot.values = next;
    snapshot.memory = generation;
    let editor = store.editors.get_mut(&id).unwrap();
    editor.clear = false;
    editor.modified.clear();
    Ok(Write {
        synchronous,
        owner,
        generation,
        bytes,
    })
}

fn replace(root: &droidvm_fs::Writable, path: &str, bytes: Vec<u8>) -> Result<(), u32> {
    let backup = format!("{path}.bak");
    let file = path.as_bytes();
    let bak = backup.as_bytes();
    if root.has_file(file) {
        if root.has_file(bak) {
            root.unlink(file)?;
        } else {
            root.rename(file, bak)?;
        }
    }
    // create publishes complete bytes or fails without leaving a partial file.
    root.create(file, bytes)?;
    if root.has_file(bak) {
        root.unlink(bak)?;
    }
    Ok(())
}

fn write(e: &mut Engine, job: Write) -> Result<bool, Error> {
    let Snapshot {
        path, disk, memory, ..
    } = loaded(e, job.owner)?;
    let root = e
        .writable_root(path.as_bytes())
        .ok_or_else(|| unsupported("missing writable preferences directory"))?;
    // SharedPreferencesImpl.java:751–774. A missing file is always written.
    if root.has_file(path.as_bytes())
        && (*disk >= job.generation || (!job.synchronous && job.generation != *memory))
    {
        return Ok(true);
    }
    if replace(root, path, job.bytes).is_err() {
        return Ok(false);
    }
    e.java_methods
        .preferences
        .entries
        .get_mut(&job.owner)
        .unwrap()
        .disk = job.generation;
    Ok(true)
}

pub(super) fn commit(e: &mut Engine, id: u64) -> Result<Returned, Error> {
    if !crate::jni::is_attached(e) {
        return Err(unsupported("commit requires an attached thread"));
    }
    let job = memory(e, id, true)?;
    // Only earlier writes on this file prevent a direct synchronous write.
    if e.java_methods
        .preferences
        .pending
        .iter()
        .any(|prior| prior.owner == job.owner)
    {
        if crate::jni::take_interrupt(e)? {
            // An interrupted wait does not cancel the enqueued write.
            e.java_methods.preferences.pending.push_back(job);
            return Ok(Returned::Word(0));
        }
        // An older failed apply does not determine this commit's result.
        drain(e)?;
    }
    let success = write(e, job)?;
    // CountDownLatch.await() observes and clears an existing interruption.
    let interrupted = crate::jni::take_interrupt(e)?;
    Ok(Returned::Word(u32::from(success && !interrupted)))
}

// SharedPreferencesImpl.java:483–521. The caller sees the new values on
// return while the detached snapshot waits for a guest work step.
pub(super) fn apply(e: &mut Engine, id: u64) -> Result<Returned, Error> {
    let job = memory(e, id, false)?;
    e.java_methods.preferences.pending.push_back(job);
    Ok(Returned::Void)
}

// QueuedWork.java:249–259,277–302. Execute FIFO on an explicit VM step.
// Continue on a guest storage failure so unrelated files are not stranded.
fn drain(e: &mut Engine) -> Result<bool, Error> {
    let mut success = true;
    while let Some(job) = e.java_methods.preferences.pending.pop_front() {
        success &= write(e, job)?;
    }
    Ok(success)
}

impl Engine {
    /// Run all queued preference writes against the guest VFS in FIFO order.
    /// This only advances preference work. It does not sync a host disk.
    pub fn drain_guest_preference_writes(&mut self) -> Result<(), Error> {
        if drain(self)? {
            Ok(())
        } else {
            Err(std::io::Error::other("one or more guest preference writes failed").into())
        }
    }
}

#[cfg(test)]
mod tests;
