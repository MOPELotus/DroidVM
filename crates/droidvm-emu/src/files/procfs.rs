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

/// The process command line, as the kernel exposes it: every argument
/// including the trailing one is followed by a NUL, so a reader sees
/// `argv[0]\0argv[1]\0...argv[n-1]\0`.
///
/// The bytes come from the guest's own argv block, which the kernel reads from
/// `mm->arg_start`. That is deliberately **not** the thread name: Linux caps a
/// task's `comm` at `TASK_COMM_LEN`, so an application whose package name is
/// longer than 15 bytes has a truncated `/proc/self/comm` while its cmdline
/// still carries the full name.
pub(super) fn cmdline(e: &Engine) -> Result<Vec<u8>, Error> {
    let [count, argv, _] = e
        .arguments
        .ok_or_else(|| Error::Scheduler("process arguments are not published".into()))?;
    let mut out = Vec::new();
    for index in 0..count {
        let slot = argv
            .checked_add(index * 8)
            .ok_or_else(|| Error::Allocation("argv address overflow".into()))?;
        let pointer = e.read_u64(slot)?;
        if pointer == 0 {
            break;
        }
        // Each argument is already NUL-terminated in guest memory.
        out.extend_from_slice(e.read_cstr(pointer)?.as_bytes());
        out.push(0);
    }
    Ok(out)
}
