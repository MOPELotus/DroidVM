// Selected process-leader fields from Android common android16-6.12
// fs/proc/array.c. Unsupported kernel statistics are omitted.
use crate::{Engine, Error};
use std::io::Write;

// Available includes reclaimable pages, so it cannot determine MemFree.
pub(crate) fn meminfo(engine: &Engine) -> Result<Vec<u8>, Error> {
    let (total, available) = engine.properties.memory_kb()?;
    let mut out = Vec::new();
    for (label, kb) in [("MemTotal:", total), ("MemAvailable:", available)] {
        writeln!(out, "{label:<15} {kb:>8} kB").unwrap();
    }
    Ok(out)
}

// Device descriptors, process snapshots and CPU topology occupy reserved
// namespaces. Guest inventories carry no block device or disk format.
pub(crate) fn mounts(engine: &Engine) -> Vec<u8> {
    let mut out = Vec::new();
    for (source, root) in [("tmpfs", "/dev"), ("proc", "/proc"), ("sysfs", "/sys")] {
        writeln!(out, "{source} {root} {source} ro 0 0").unwrap();
    }
    for root in engine.mounts.roots() {
        mount_row(&mut out, root, b"none ro");
    }
    for writable in &engine.writable {
        mount_row(&mut out, writable.root(), b"tmpfs rw");
    }
    out
}

fn mount_row(out: &mut Vec<u8>, root: &[u8], options: &[u8]) {
    out.extend_from_slice(b"none ");
    for &byte in root {
        match byte {
            b' ' | b'\t' | b'\n' | b'\\' | b'#' => write!(out, "\\{byte:03o}").unwrap(),
            _ => out.push(byte),
        }
    }
    out.push(b' ');
    out.extend_from_slice(options);
    out.extend_from_slice(b" 0 0\n");
}

pub(super) fn status(e: &Engine) -> Result<Vec<u8>, Error> {
    let leader = e.process_id;
    let name = e
        .thread_names
        .bytes(leader)
        .ok_or_else(|| Error::Scheduler("unknown process leader name".into()))?;
    let mut out = b"Name:\t".to_vec();
    for byte in name {
        match *byte {
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b => out.push(b),
        }
    }
    out.push(b'\n');
    let state = if e.scheduler.is_blocked(leader) {
        "S (sleeping)"
    } else {
        "R (running)"
    };
    writeln!(out, "State:\t{state}")?;
    writeln!(out, "Tgid:\t{leader}")?;
    writeln!(out, "Pid:\t{leader}")?;
    if leader == 1 {
        // This engine's single process is the root of its PID namespace.
        writeln!(out, "PPid:\t0")?;
    }
    let size = e.uc.mem_regions()?.iter().try_fold(0u64, |n, r| {
        n.checked_add(r.end - r.begin)
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| Error::Allocation("guest address space size overflow".into()))
    })?;
    writeln!(out, "VmSize:\t{:8} kB", size / 1024)?;
    writeln!(out, "Threads:\t{}", e.pthreads.live_count())?;
    writeln!(out, "SigBlk:\t{:016x}", e.signal_masks.get(leader))?;
    Ok(out)
}

/// Android common android16-6.12 fs/proc/base.c:287–355. Snapshot the
/// original argument range at open. Reassigning argv[0] or renaming a
/// thread does not move this range. Embedded NULs and non-UTF8 bytes
/// written into the original memory are visible to subsequent opens.
pub(super) fn cmdline(e: &mut Engine) -> Result<Vec<u8>, Error> {
    e.process_arguments()?;
    let (text, len) = e
        .argument_span
        .ok_or_else(|| Error::Scheduler("missing argument span".into()))?;
    let bytes = e.read(text, len)?;
    if bytes.last() != Some(&0) {
        return Err(Error::UnsupportedImport(
            "proc cmdline setproctitle layout".into(),
        ));
    }
    Ok(bytes)
}

pub(crate) fn snapshot_path(path: &[u8]) -> bool {
    if matches!(
        path,
        b"/proc/self/maps"
            | b"/proc/self/smaps"
            | b"/proc/self/mountinfo"
            | b"/proc/stat"
            | b"/proc/uptime"
            | b"/proc/loadavg"
            | b"/proc/cpuinfo"
            | b"/proc/self/limits"
            | b"/proc/self/statm"
            | b"/proc/self/net/tcp"
            | b"/proc/self/net/tcp6"
    ) {
        return true;
    }
    let Some(tail) = path.strip_prefix(b"/proc/") else {
        return false;
    };
    let Some(slash) = tail.iter().position(|&b| b == b'/') else {
        return false;
    };
    let (pid, leaf) = tail.split_at(slash);
    matches!(leaf, b"/cmdline" | b"/status" | b"/stat" | b"/cgroup")
        && matches!(pid.first(), Some(b'1'..=b'9'))
        && std::str::from_utf8(pid).is_ok_and(|s| s.parse::<i32>().is_ok())
}

impl Engine {
    /// Bind the exact bytes of a numeric guest PID's cmdline, including any NULs.
    /// This does not modify the argument memory exposed by /proc/self/cmdline.
    pub fn configure_guest_process_cmdline(&mut self, pid: i32, bytes: &[u8]) -> Result<(), Error> {
        self.configure_guest_process_file(pid, "cmdline", bytes)
    }

    /// Bind a positive guest PID's cmdline, status, stat or cgroup file.
    pub fn configure_guest_process_file(
        &mut self,
        pid: i32,
        leaf: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        self.configure_guest_proc_file(format!("/proc/{pid}/{leaf}").as_bytes(), bytes)
    }

    /// Bind a read-only guest proc file from the allowlist in CONTRACT §3.4.
    /// Each open captures the current bytes. Existing descriptors retain their snapshot.
    pub fn configure_guest_proc_file(&mut self, path: &[u8], bytes: &[u8]) -> Result<(), Error> {
        if !snapshot_path(path) || self.absent_paths.iter().any(|p| p == path) {
            return Err(Error::DeviceProfile(format!(
                "invalid or absent guest proc path: {}",
                String::from_utf8_lossy(path)
            )));
        }
        self.proc_snapshots.insert(path.to_vec(), bytes.to_vec());
        Ok(())
    }

    pub(crate) fn guest_proc_file(&self, path: &[u8]) -> Result<&[u8], Error> {
        self.proc_snapshots
            .get(path)
            .map(Vec::as_slice)
            .ok_or_else(|| {
                Error::UnsupportedImport(format!(
                    "unbound guest proc file: {}",
                    String::from_utf8_lossy(path)
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{access_path, open_path};
    use crate::syscall::{newfstatat::node, stat::Node};

    #[test]
    fn proc_inputs_are_explicit_read_only_and_stable_per_open() {
        let mut e = Engine::new().unwrap();
        for path in [
            b"/proc/self/maps".as_slice(),
            b"/proc/self/smaps",
            b"/proc/self/mountinfo",
            b"/proc/1/cmdline",
            b"/proc/2147483647/cmdline",
            b"/proc/1/status",
            b"/proc/1/stat",
            b"/proc/1/cgroup",
            b"/proc/stat",
            b"/proc/uptime",
            b"/proc/loadavg",
            b"/proc/cpuinfo",
            b"/proc/self/limits",
            b"/proc/self/statm",
            b"/proc/self/net/tcp",
            b"/proc/self/net/tcp6",
        ] {
            assert!(matches!(
                open_path(&mut e, path, 0),
                Err(Error::UnsupportedImport(_))
            ));
            assert!(access_path(&e, path, 4).is_err());
            assert!(node(&e, path).is_err());
            e.configure_guest_proc_file(path, b"abc\n").unwrap();
            assert!(e.declare_absent_paths([path.to_vec()]).is_err());
            assert_eq!(access_path(&e, path, 4).unwrap(), Ok(()));
            assert_eq!(access_path(&e, path, 2).unwrap(), Err(13));
            for flags in [1, 2, 0x200] {
                assert_eq!(open_path(&mut e, path, flags).unwrap(), Err(13));
            }
            assert_eq!(open_path(&mut e, path, 0x10000).unwrap(), Err(20));
            let fd = open_path(&mut e, path, 0).unwrap().unwrap();
            assert_eq!(e.descriptors.link_target(fd), Some(path));
            let old = Some(Node::Regular {
                size: 4,
                permissions: 0o400,
            });
            assert_eq!(node(&e, path).unwrap(), old);
            e.configure_guest_proc_file(path, b"").unwrap();
            assert_eq!(
                node(&e, format!("/proc/self/fd/{fd}").as_bytes()).unwrap(),
                old
            );
            assert_eq!(e.descriptors.snapshot_at(fd, 1), Some(b"bc\n".as_slice()));
            let next = open_path(&mut e, path, 0).unwrap().unwrap();
            assert_eq!(e.descriptors.snapshot_at(next, 0), Some(b"".as_slice()));
        }
    }

    #[test]
    fn pid_cmdlines_are_independent_and_require_canonical_positive_pids() {
        let mut e = Engine::new().unwrap();
        for pid in [0, -1, i32::MIN] {
            assert!(e.configure_guest_process_cmdline(pid, b"").is_err());
        }
        for path in [
            b"/proc//cmdline".as_slice(),
            b"/proc/01/cmdline",
            b"/proc/+1/cmdline",
            b"/proc/2147483648/cmdline",
            b"/proc/1/../2/cmdline",
            b"/proc/1/cmdline/",
            b"/proc/1/status/",
            b"/proc/1/task/2/stat",
            b"/proc/self/cmdline",
        ] {
            assert!(e.configure_guest_proc_file(path, b"x").is_err());
        }
        let missing = b"/proc/2/cmdline";
        e.declare_absent_paths([missing.to_vec()]).unwrap();
        assert!(e.configure_guest_process_cmdline(2, b"").is_err());
        assert_eq!(open_path(&mut e, missing, 0).unwrap(), Err(2));
        assert_eq!(access_path(&e, missing, 0).unwrap(), Err(2));
        assert_eq!(node(&e, missing).unwrap(), None);
        for (pid, bytes) in [(1, b"a\0\xff".as_slice()), (42, b"")] {
            e.configure_guest_process_cmdline(pid, bytes).unwrap();
        }
        for (path, expected) in [
            (b"/proc/1/cmdline".as_slice(), b"a\0\xff".as_slice()),
            (b"/proc/42/cmdline", b""),
        ] {
            let fd = open_path(&mut e, path, 0).unwrap().unwrap();
            assert_eq!(e.descriptors.snapshot_at(fd, 0), Some(expected));
        }
    }

    #[test]
    fn process_files_use_exact_pid_and_leaf_bindings() {
        let mut e = Engine::new().unwrap();
        for leaf in ["cmdline", "status", "stat", "cgroup"] {
            e.configure_guest_process_file(42, leaf, leaf.as_bytes())
                .unwrap();
        }
        for leaf in ["cmdline", "status", "stat", "cgroup"] {
            let path = format!("/proc/42/{leaf}");
            assert_eq!(e.guest_proc_file(path.as_bytes()).unwrap(), leaf.as_bytes());
            assert!(access_path(&e, format!("/proc/43/{leaf}").as_bytes(), 0).is_err());
        }
        assert!(access_path(&e, b"/proc/stat", 0).is_err());
        for leaf in [
            "",
            "maps",
            "STAT",
            "../stat",
            "stat/extra",
            "/status",
            "status\0",
        ] {
            assert!(e.configure_guest_process_file(42, leaf, b"").is_err());
        }
        assert!(e.configure_guest_process_file(0, "stat", b"").is_err());
    }

    #[test]
    fn proc_inputs_reject_other_and_declared_absent_paths() {
        let mut e = Engine::new().unwrap();
        let path = b"/proc/self/maps";
        e.declare_absent_paths([path.to_vec()]).unwrap();
        for name in [
            path.as_slice(),
            b"/proc/1/maps",
            b"/proc/self/status",
            b"/proc/self/../maps",
        ] {
            assert!(e.configure_guest_proc_file(name, b"x").is_err());
        }
        assert_eq!(open_path(&mut e, path, 0).unwrap(), Err(2));
        assert_eq!(access_path(&e, path, 0).unwrap(), Err(2));
        assert_eq!(node(&e, path).unwrap(), None);
    }
}
