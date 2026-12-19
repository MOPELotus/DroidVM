//! Android 16 LP64 standard-stream layout and raw stream callbacks.
//! The three descriptors are virtual pipes: stdin is memory-fed; outputs are captured.
pub(crate) mod formatted;
#[cfg(test)]
mod import_tests;
mod scan;
use crate::{clocks, Engine, Error};
use std::collections::VecDeque;

const FILE_SIZE: u64 = 152;
const EXT_SIZE: u64 = 120;

// Host-side ceiling for simultaneously open guest FILE objects, independent of
// the descriptor table limit. Each entry owns one FILE and one extension block.
const MAX_OPEN_FILES: usize = 256;

#[derive(Debug)]
pub(crate) struct Stdio {
    base: u64,
    input: VecDeque<u8>,
    output: [Vec<u8>; 2],
    /// `fopen`-allocated FILE objects, in allocation order. The three standard
    /// streams keep their fixed slots and are never listed here.
    files: Vec<OpenFile>,
}

#[derive(Debug)]
struct OpenFile {
    file: u64,
}

pub fn is_data(name: &str) -> bool {
    matches!(name, "__sF" | "stdin" | "stdout" | "stderr")
}
// Bionic stdio.cpp:247–269,631–668,1067–1079. AArch64 has 64-bit
// long, off_t and off64_t. Guest streams are unbuffered and serialized.
fn canonical(name: &str) -> &str {
    match name {
        "fopen64" => "fopen",
        "fseek" | "fseeko64" => "fseeko",
        "ftell" | "ftello64" => "ftello",
        "fflush_unlocked" => "fflush",
        _ => name,
    }
}

pub fn supports(name: &str) -> bool {
    let name = canonical(name);
    matches!(
        name,
        "__sread"
            | "__swrite"
            | "__sclose"
            | "__sseek64"
            | "fileno"
            | "feof"
            | "ferror"
            | "clearerr"
            | "snprintf"
            | "vsnprintf"
            | "sprintf"
            | "vsprintf"
            | "sscanf"
            | "vsscanf"
            | "fopen"
            | "fclose"
            | "fseeko"
            | "ftello"
            | "fgets"
            | "fread"
            | "fwrite"
            | "fflush"
    )
}

fn ensure(engine: &mut Engine) -> Result<(), Error> {
    if engine.stdio.is_some() {
        return Ok(());
    }
    let base = engine.alloc_data(FILE_SIZE * 3, 8)?;
    let extensions = engine.alloc_data(EXT_SIZE * 3, 8)?;
    engine.write(base, &[0; (FILE_SIZE * 3) as usize])?;
    engine.write(extensions, &[0; (EXT_SIZE * 3) as usize])?;
    let close = engine.import_stub("__sclose")?;
    let read = engine.import_stub("__sread")?;
    let write = engine.import_stub("__swrite")?;
    let seek = engine.import_stub("__sseek64")?;
    for fd in 0..3 {
        let file = base + fd * FILE_SIZE;
        let ext = extensions + fd * EXT_SIZE;
        // Verified against Bionic local.h/stdio.cpp and LP64 pthread_types.h.
        engine.write_u32(file + 16, [4, 8, 10][fd as usize])?;
        engine.write_u32(file + 20, fd as u32)?;
        engine.write_u64(file + 48, file)?;
        engine.write_u64(file + 56, close)?;
        engine.write_u64(file + 64, read)?;
        engine.write_u64(file + 80, write)?;
        engine.write_u64(file + 88, ext)?;
        engine.write(ext + 56, &0x4000_u16.to_le_bytes())?; // recursive mutex
        engine.write_u64(ext + 104, seek)?;
    }
    engine.stdio = Some(Stdio {
        base,
        input: VecDeque::new(),
        output: [Vec::new(), Vec::new()],
        files: Vec::new(),
    });
    Ok(())
}

// Android 16 upstream-openbsd/lib/libc/stdio/flags.c:46–104 and
// stdio/local.h:144–148. Keep the descriptor flags separate from FILE flags.
fn mode_flags(mode: &[u8]) -> Result<(u32, u32), Error> {
    let (mut access, mut options, mut stream) = match mode.first() {
        Some(b'r') => (0, 0, 4),
        Some(b'w') => (1, 0x40 | 0x200, 8),
        Some(b'a') => (1, 0x40 | 0x400, 8),
        _ => return Err(Error::UnsupportedImport("fopen mode".into())),
    };
    for byte in &mode[1..] {
        match byte {
            b'b' => {}
            b'+' => {
                access = 2; // O_RDWR
                stream = 0x10; // __SRW
            }
            b'e' => options |= 0x8_0000, // O_CLOEXEC
            _ => return Err(Error::UnsupportedImport("fopen mode".into())),
        }
    }
    Ok((access | options, stream))
}

// Bionic fopen returns NULL and sets errno; it never reports a libc error.
fn fopen(engine: &mut Engine) -> Result<(), Error> {
    ensure(engine)?;
    let path_ptr = engine.reg(0)?;
    let mode_ptr = engine.reg(1)?;
    // bionic's fopen reports a failure with a NULL FILE and errno set; a
    // caller checks the pointer against zero, so `-1` would read as success.
    if path_ptr == 0 || mode_ptr == 0 {
        clocks::failure(engine, 22)?;
        return engine.set_ret(0);
    }
    let path = engine.read_cstr(path_ptr)?;
    let mode = engine.read_cstr(mode_ptr)?;
    // An unmodeled mode is a host error: the guest must not see a success.
    let (flags, stream) = mode_flags(mode.as_bytes())?;
    let fd = match crate::files::open_path(engine, path.as_bytes(), flags)? {
        Ok(fd) => fd,
        Err(errno) => {
            clocks::failure(engine, errno)?;
            return engine.set_ret(0);
        }
    };
    let file = engine.alloc_data(FILE_SIZE, 8)?;
    let extension = engine.alloc_data(EXT_SIZE, 8)?;
    engine.write(file, &[0; FILE_SIZE as usize])?;
    engine.write(extension, &[0; EXT_SIZE as usize])?;
    // The same layout the three standard streams use, so __sread, __swrite,
    // __sclose and __sseek64 reach the descriptor through FILE._file.
    let close = engine.import_stub("__sclose")?;
    let read = engine.import_stub("__sread")?;
    let write = engine.import_stub("__swrite")?;
    let seek = engine.import_stub("__sseek64")?;
    engine.write_u32(file + 16, stream)?;
    engine.write_u32(file + 20, fd as u32)?;
    engine.write_u64(file + 48, file)?;
    engine.write_u64(file + 56, close)?;
    engine.write_u64(file + 64, read)?;
    engine.write_u64(file + 80, write)?;
    engine.write_u64(file + 88, extension)?;
    engine.write(extension + 56, &0x4000_u16.to_le_bytes())?;
    engine.write_u64(extension + 104, seek)?;
    let stdio = engine.stdio.as_mut().expect("stdio installed above");
    if stdio.files.len() >= MAX_OPEN_FILES {
        let _ = engine.descriptors.close(fd);
        return clocks::failure(engine, 24);
    }
    if stdio.files.try_reserve(1).is_err() {
        let _ = engine.descriptors.close(fd);
        return clocks::failure(engine, 12);
    }
    stdio.files.push(OpenFile { file });
    // stdio/stdio.cpp:229–267. O_APPEND alone only positions writes.
    if flags & 0x400 != 0 {
        crate::files::seek(engine, fd, 0, 2, crate::syscall::Abi::Libc)?;
    }
    engine.set_ret(file)
}

// Bionic fseeko/ftello/fread/fwrite/fgets/fputs/fflush on an unbuffered FILE.
// The guest reaches these after fopen on a regular file. All of them operate
// on the descriptor through FILE._file, which keeps the stream callbacks
// (__sread/__swrite/__sseek64) and these entry points consistent.
fn stream_fd(engine: &Engine, pointer: u64) -> Result<i32, Error> {
    if !known_file(engine, pointer) {
        return Err(Error::GuestAbort("unknown FILE/cookie pointer".into()));
    }
    Ok(u32::from_le_bytes(engine.read(pointer + 20, 4)?.try_into().unwrap()) as i32)
}

fn fseeko(engine: &mut Engine) -> Result<(), Error> {
    ensure(engine)?;
    let pointer = engine.reg(0)?;
    let mut offset = engine.reg(1)? as i64;
    let mut whence = engine.reg(2)? as u32;
    let fd = stream_fd(engine, pointer)?;
    // Bionic stdio.cpp:592–635. Convert SEEK_CUR using the stream position
    // and reject lseek-only whence values before attempting the seek.
    if whence == 1 {
        ftello(engine)?;
        let current = engine.reg(0)?;
        if current == u64::MAX {
            return Ok(());
        }
        offset = offset.wrapping_add(current as i64);
        whence = 0;
    } else if whence != 0 && whence != 2 {
        return clocks::failure(engine, 22);
    }
    crate::files::seek(engine, fd, offset, whence, crate::syscall::Abi::Libc)?;
    if engine.reg(0)? == u64::MAX {
        return Ok(());
    }
    let flags = u32::from_le_bytes(engine.read(pointer + 16, 4)?.try_into().unwrap());
    engine.write_u32(pointer + 16, flags & !0x20)?;
    engine.set_ret(0)
}

fn ftello(engine: &mut Engine) -> Result<(), Error> {
    ensure(engine)?;
    let pointer = engine.reg(0)?;
    let fd = stream_fd(engine, pointer)?;
    // SEEK_CUR with a zero offset reports the current position.
    crate::files::seek(engine, fd, 0, 1, crate::syscall::Abi::Libc)
}

// Android 16 stdio.cpp:1102–1193 and local.h:149–150. The guest
// descriptor path is unbuffered. Short transfers can include part of
// another element, so retain the bytes and count only whole elements.
fn block_io(engine: &mut Engine, write: bool) -> Result<(), Error> {
    ensure(engine)?;
    let buffer = engine.reg(0)?;
    let size = engine.reg(1)?;
    let count = engine.reg(2)?;
    let file = engine.reg(3)?;
    let fd = stream_fd(engine, file)?;
    let flags = u32::from_le_bytes(engine.read(file + 16, 4)?.try_into().unwrap());
    let Some(total) = size.checked_mul(count) else {
        clocks::set_errno(engine, 75)?; // EOVERFLOW
        engine.write_u32(file + 16, flags | 0x40)?;
        return engine.set_ret(0);
    };
    if total == 0 || (!write && flags & 0x20 != 0) {
        return engine.set_ret(0);
    }
    let mut done = 0;
    while done < total {
        let chunk = (total - done).min(i32::MAX as u64);
        let address = buffer
            .checked_add(done)
            .ok_or_else(|| Error::Allocation("stdio buffer address overflow".into()))?;
        if write {
            crate::files::write(engine, fd, address, chunk)?;
        } else {
            crate::files::read(engine, fd, address, chunk)?;
        }
        let bytes = engine.reg(0)?;
        if bytes == u64::MAX || bytes == 0 {
            let indicator = if !write && bytes == 0 { 0x20 } else { 0x40 };
            engine.write_u32(file + 16, flags | indicator)?;
            break;
        }
        done += bytes;
    }
    engine.set_ret(done / size)
}

// Android 16 stdio.cpp: n <= 0 is a fortify fatal; n == 1 writes NUL.
fn fgets(engine: &mut Engine) -> Result<(), Error> {
    ensure(engine)?;
    let buffer = engine.reg(0)?;
    let size = engine.reg(1)? as i32;
    let file = engine.reg(2)?;
    let fd = stream_fd(engine, file)?;
    if size <= 0 {
        return Err(Error::GuestAbort(format!("fgets: buffer size {size} <= 0")));
    }
    crate::libc_memory::access(engine, buffer, size as u64, true)?;
    let mut used = 0;
    while used < size as u64 - 1 {
        let flags = u32::from_le_bytes(engine.read(file + 16, 4)?.try_into().unwrap());
        if flags & 0x20 != 0 {
            return engine.set_ret(0);
        }
        crate::files::read(engine, fd, buffer + used, 1)?;
        let count = engine.reg(0)?;
        if count == 0 || count == u64::MAX {
            let flags = u32::from_le_bytes(engine.read(file + 16, 4)?.try_into().unwrap());
            engine.write_u32(file + 16, flags | if count == 0 { 0x20 } else { 0x40 })?;
            if used == 0 {
                return engine.set_ret(0);
            }
            break;
        }
        let byte = engine.read(buffer + used, 1)?[0];
        used += 1;
        if byte == b'\n' {
            break;
        }
    }
    engine.write(buffer + used, &[0])?;
    engine.set_ret(buffer)
}
fn fflush(engine: &mut Engine) -> Result<(), Error> {
    ensure(engine)?;
    let pointer = engine.reg(0)?;
    // A null stream flushes all outputs. Bionic rejects an explicit
    // input-only stream even when there are no pending output bytes.
    if pointer != 0 {
        stream_fd(engine, pointer)?;
        let flags = u32::from_le_bytes(engine.read(pointer + 16, 4)?.try_into().unwrap());
        if flags & (0x08 | 0x10) == 0 {
            return clocks::failure(engine, 9);
        }
    }
    engine.set_ret(0)
}

fn fclose(engine: &mut Engine) -> Result<(), Error> {
    ensure(engine)?;
    let pointer = engine.reg(0)?;
    let index = {
        let stdio = engine.stdio.as_ref().expect("stdio installed above");
        match stdio.files.iter().position(|open| open.file == pointer) {
            Some(index) => index,
            // Bionic fclose on the three standard streams closes them; that is
            // not modeled, so report EINVAL instead of corrupting their slots.
            None => return clocks::failure(engine, 22),
        }
    };
    let fd = u32::from_le_bytes(engine.read(pointer + 20, 4)?.try_into().unwrap()) as i32;
    crate::files::close(engine, fd)?;
    engine
        .stdio
        .as_mut()
        .expect("stdio installed above")
        .files
        .remove(index);
    engine.set_ret(0)
}

pub fn data(engine: &mut Engine, name: &str) -> Result<u64, Error> {
    ensure(engine)?;
    let base = engine.stdio.as_ref().unwrap().base;
    if name == "__sF" {
        return Ok(base);
    }
    if let Some(address) = engine.imports.get(name) {
        return Ok(*address);
    }
    let index = match name {
        "stdin" => 0,
        "stdout" => 1,
        "stderr" => 2,
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    let cell = engine.alloc_data(8, 8)?;
    engine.write_u64(cell, base + index * FILE_SIZE)?;
    engine.imports.insert(name.into(), cell);
    Ok(cell)
}

// Any FILE the VM handed out: the three standard streams or an fopen slot.
// Only the stream cookie lookup uses `descriptor`; the stream callbacks
// themselves only need a recognized pointer.
fn known_file(engine: &Engine, pointer: u64) -> bool {
    let stdio = engine.stdio.as_ref().unwrap();
    pointer
        .checked_sub(stdio.base)
        .is_some_and(|offset| offset < FILE_SIZE * 3 && offset % FILE_SIZE == 0)
        || stdio.files.iter().any(|open| open.file == pointer)
}

pub fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let name = canonical(name);
    if matches!(name, "sscanf" | "vsscanf") {
        return scan::scan(engine, name == "vsscanf");
    }
    if matches!(name, "snprintf" | "vsnprintf") {
        return formatted::printf(engine, name == "vsnprintf", true);
    }
    if matches!(name, "sprintf" | "vsprintf") {
        return formatted::printf(engine, name == "vsprintf", false);
    }
    if matches!(
        name,
        "fopen" | "fclose" | "fseeko" | "ftello" | "fread" | "fwrite" | "fflush" | "fgets"
    ) {
        return match name {
            "fopen" => fopen(engine),
            "fclose" => fclose(engine),
            "fseeko" => fseeko(engine),
            "ftello" => ftello(engine),
            "fgets" => fgets(engine),
            "fread" => block_io(engine, false),
            "fwrite" => block_io(engine, true),
            _ => fflush(engine),
        };
    }
    ensure(engine)?;
    let pointer = engine.reg(0)?;
    if !known_file(engine, pointer) {
        return Err(Error::GuestAbort("unknown FILE/cookie pointer".into()));
    }
    let fd = u32::from_le_bytes(engine.read(pointer + 20, 4)?.try_into().unwrap()) as i32;
    let flags = u32::from_le_bytes(engine.read(pointer + 16, 4)?.try_into().unwrap());
    let result = match name {
        "fileno" => fd as u64,
        "feof" => u64::from(flags & 0x20 != 0),
        "ferror" => u64::from(flags & 0x40 != 0),
        "clearerr" => {
            engine.write_u32(pointer + 16, flags & !0x60)?;
            0
        }
        "__sread" | "__swrite" => return transfer(engine, name, fd),
        "__sclose" => {
            // An fopen slot keeps its entry until fclose; closing the
            // descriptor here must not orphan the FILE object.
            crate::files::close(engine, fd)?;
            return engine.set_ret(0);
        }
        "__sseek64" => {
            return crate::files::seek(
                engine,
                fd,
                engine.reg(1)? as i64,
                engine.reg(2)? as u32,
                crate::syscall::Abi::Libc,
            )
        }
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    engine.set_ret(result)
}

fn transfer(engine: &mut Engine, name: &str, fd: i32) -> Result<(), Error> {
    let buffer = engine.reg(1)?;
    let count = engine.reg(2)? as u32 as i32;
    if count < 0 {
        return clocks::failure(engine, 22);
    }
    if name == "__sread" {
        crate::files::read(engine, fd, buffer, count as u64)
    } else {
        crate::files::write(engine, fd, buffer, count as u64)
    }
}
pub(crate) fn read_input(
    engine: &mut Engine,
    buffer: u64,
    count: u64,
    abi: crate::syscall::Abi,
) -> Result<(), Error> {
    ensure(engine)?;
    let available = engine.stdio.as_ref().unwrap().input.len() as u64;
    let total = count.min(available);
    let mut bytes = [0_u8; crate::PAGE as usize];
    let mut offset = 0;
    while offset < total {
        let Some(address) = buffer.checked_add(offset) else {
            break;
        };
        let size = (total - offset).min(crate::PAGE - (address & (crate::PAGE - 1))) as usize;
        let input = &engine.stdio.as_ref().unwrap().input;
        let (front, back) = input.as_slices();
        let split = size.min(front.len());
        bytes[..split].copy_from_slice(&front[..split]);
        bytes[split..size].copy_from_slice(&back[..size - split]);
        if let Err(error) = crate::libc_memory::write(engine, address, &bytes[..size]) {
            if !crate::files::memory_fault(&error) {
                return Err(error);
            }
            if offset == 0 {
                return abi.failure(engine, 14);
            }
            break;
        }
        // Consume only the prefix committed to guest memory.
        engine.stdio.as_mut().unwrap().input.drain(..size);
        offset += size as u64;
    }
    engine.set_ret(offset)
}
pub(crate) fn write_output(
    engine: &mut Engine,
    output: usize,
    buffer: u64,
    count: u64,
    abi: crate::syscall::Abi,
) -> Result<(), Error> {
    ensure(engine)?;
    let mut offset = 0;
    while offset < count {
        let Some(address) = buffer.checked_add(offset) else {
            return abi.failure(engine, 14);
        };
        let size = (count - offset).min(4096 - (address & 4095)) as usize;
        let bytes = match crate::libc_memory::read(engine, address, size) {
            Ok(bytes) => bytes,
            Err(error) if !crate::files::memory_fault(&error) => return Err(error),
            Err(_) if offset == 0 => return abi.failure(engine, 14),
            Err(_) => return engine.set_ret(offset),
        };
        append_output(engine, output, &bytes)?;
        offset += size as u64;
    }
    engine.set_ret(count)
}

fn append_output(engine: &mut Engine, index: usize, bytes: &[u8]) -> Result<(), Error> {
    let output = &mut engine.stdio.as_mut().unwrap().output[index];
    output
        .try_reserve(bytes.len())
        .map_err(|_| Error::Allocation("stdio capture exhausted".into()))?;
    output.extend_from_slice(bytes);
    Ok(())
}

/// Default System.err shares the guest's fd 2 sink. Java output is not
/// a guest syscall and must leave the current JNI return register and errno intact.
pub(crate) fn write_java_stderr(engine: &mut Engine, bytes: &[u8]) -> Result<(), Error> {
    use droidvm_fs::Target;
    let target = engine
        .descriptors
        .get(2)
        .filter(|entry| entry.writable())
        .map(|entry| entry.target);
    let output = match target {
        Some(Target::Standard(1)) => 0,
        Some(Target::Standard(2)) => 1,
        Some(Target::Null) => return Ok(()),
        _ => {
            return Err(Error::JavaLinkingUnavailable(
                "System.err on closed, non-writable or unsupported fd 2".into(),
            ))
        }
    };
    ensure(engine)?;
    append_output(engine, output, bytes)
}

#[cfg(test)]
pub(crate) fn captured_stderr(engine: &Engine) -> &[u8] {
    engine
        .stdio
        .as_ref()
        .map_or(&[], |stdio| stdio.output[1].as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};

    fn invoke(engine: &mut Engine, name: &str, pointer: u64, buffer: u64, count: u64) -> u64 {
        engine.set_ret(pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, buffer).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, count).unwrap();
        call(engine, name).unwrap();
        engine.reg(0).unwrap()
    }

    #[test]
    fn standard_objects_have_consistent_pointers_fields_and_callbacks() {
        let mut engine = Engine::new().unwrap();
        let base = engine.data_import("__sF").unwrap();
        for (fd, name) in ["stdin", "stdout", "stderr"].into_iter().enumerate() {
            let file = base + fd as u64 * 152;
            let cell = engine.data_import(name).unwrap();
            assert_eq!(engine.read_u64(cell).unwrap(), file);
            assert_eq!(engine.data_import(name).unwrap(), cell);
            assert_eq!(invoke(&mut engine, "fileno", file, 0, 0), fd as u64);
            assert_eq!(engine.read_u64(file + 48).unwrap(), file);
            assert_eq!(
                engine.read(file + 16, 4).unwrap(),
                [4_u32, 8, 10][fd].to_le_bytes()
            );
            for offset in [56, 64, 80] {
                assert_ne!(engine.read_u64(file + offset).unwrap(), 0);
            }
            let extension = engine.read_u64(file + 88).unwrap();
            assert_eq!(
                engine.read(extension + 56, 2).unwrap(),
                0x4000_u16.to_le_bytes()
            );
            assert_ne!(engine.read_u64(extension + 104).unwrap(), 0);
        }
        assert_eq!(engine.data_import("__sF").unwrap(), base);
    }

    #[test]
    fn fread_and_fwrite_take_the_stream_in_x3_and_count_whole_elements() {
        let mut engine = Engine::new().unwrap();
        let base = data(&mut engine, "__sF").unwrap();
        let buffer = engine.alloc_data(8, 8).unwrap();
        engine.stdio.as_mut().unwrap().input.extend(b"abcd");
        engine.uc.reg_write(RegisterARM64::X3, base).unwrap();
        assert_eq!(invoke(&mut engine, "fread", buffer, 2, 2), 2);
        assert_eq!(engine.read(buffer, 4).unwrap(), b"abcd");
        engine
            .uc
            .reg_write(RegisterARM64::X3, base + FILE_SIZE)
            .unwrap();
        assert_eq!(invoke(&mut engine, "fwrite", buffer, 2, 2), 2);
        assert_eq!(engine.stdio.as_ref().unwrap().output[0], b"abcd");

        engine.uc.reg_write(RegisterARM64::X3, buffer).unwrap();
        for name in ["fread", "fwrite"] {
            engine.set_ret(base).unwrap();
            assert!(matches!(call(&mut engine, name), Err(Error::GuestAbort(_))));
        }
    }

    #[test]
    fn input_is_consumed_once_and_output_captures_actual_guest_bytes() {
        let mut engine = Engine::new().unwrap();
        let base = data(&mut engine, "__sF").unwrap();
        let buffer = engine.alloc_data(16, 8).unwrap();
        engine.write(buffer, &[0xaa; 16]).unwrap();
        engine.stdio.as_mut().unwrap().input.extend(b"hello");
        assert_eq!(invoke(&mut engine, "__sread", base, buffer, 3), 3);
        assert_eq!(engine.read(buffer, 4).unwrap(), [b'h', b'e', b'l', 0xaa]);
        assert_eq!(invoke(&mut engine, "__sread", base, buffer + 3, 8), 2);
        assert_eq!(invoke(&mut engine, "__sread", base, buffer, 8), 0);
        assert_eq!(
            invoke(&mut engine, "__swrite", base + FILE_SIZE, buffer, 5),
            5
        );
        assert_eq!(engine.stdio.as_ref().unwrap().output[0], b"hello");
        assert_eq!(engine.stdio.as_ref().unwrap().output[1], Vec::<u8>::new());
    }

    #[test]
    fn snprintf_formats_observed_string_and_int_with_bounded_termination() {
        let mut engine = Engine::new().unwrap();
        let format = engine.alloc_data(16, 1).unwrap();
        engine.write(format, b"%s:%d \0").unwrap();
        let text = engine.alloc_data(16, 1).unwrap();
        engine.write(text, b"alpha\0").unwrap();
        let destination = engine.alloc_data(32, 8).unwrap();
        for (capacity, expected) in [(32, &b"alpha:-1 \0"[..]), (6, b"alpha\0"), (1, b"\0")] {
            engine.write(destination, &[0xaa; 16]).unwrap();
            for (register, value) in [
                (RegisterARM64::X0, destination),
                (RegisterARM64::X1, capacity),
                (RegisterARM64::X2, format),
                (RegisterARM64::X3, text),
                (RegisterARM64::X4, u64::from(u32::MAX)),
            ] {
                engine.uc.reg_write(register, value).unwrap();
            }
            call(&mut engine, "snprintf").unwrap();
            assert_eq!(engine.reg(0).unwrap(), 9);
            let mut expected_buffer = vec![0xaa; 16];
            expected_buffer[..expected.len()].copy_from_slice(expected);
            assert_eq!(engine.read(destination, 16).unwrap(), expected_buffer);
            engine.write(destination, &[0xaa; 16]).unwrap();
        }
        engine.uc.reg_write(RegisterARM64::X0, u64::MAX).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 0).unwrap();
        call(&mut engine, "snprintf").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 9);

        let percent = engine.alloc_data(8, 1).unwrap();
        engine.write(percent, b"%%\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, destination).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 32).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, percent).unwrap();
        call(&mut engine, "snprintf").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 1);
        assert_eq!(engine.read(destination, 2).unwrap(), b"%\0");

        engine.write(percent, b"%lf\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, destination).unwrap();
        engine
            .uc
            .reg_write(RegisterARM64::D0, 1.25_f64.to_bits())
            .unwrap();
        call(&mut engine, "snprintf").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 8);
        assert_eq!(engine.read(destination, 9).unwrap(), b"1.250000\0");

        // An unmodeled conversion still fails before writing anything.
        let unsupported = engine.alloc_data(8, 1).unwrap();
        engine.write(unsupported, b"%n\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, destination).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, unsupported).unwrap();
        assert!(matches!(
            call(&mut engine, "snprintf"),
            Err(Error::UnsupportedImport(reason)) if reason.contains("specifier 'n'")
        ));
        assert_eq!(engine.read(destination, 9).unwrap(), b"1.250000\0");
    }

    #[test]
    fn sprintf_formats_register_arguments_and_terminates_full_output() {
        use RegisterARM64::*;
        let mut engine = Engine::new().unwrap();
        let format = engine.alloc_data(64, 1).unwrap();
        let destination = engine.alloc_data(128, 1).unwrap();
        let text = engine.alloc_data(8, 1).unwrap();
        engine.write(text, b"alpha\0").unwrap();
        for (register, value) in [(D0, 1.25_f64), (D1, 12.5), (D2, 0.125)] {
            engine.uc.reg_write(register, value.to_bits()).unwrap();
        }
        for (pattern, words, expected) in [
            (
                &b"%s:%d:%u:%x:%c:%%\0"[..],
                &[text, u64::MAX, u64::MAX, 0xab, u64::from(b'Z')][..],
                &b"alpha:-1:4294967295:ab:Z:%"[..],
            ),
            (
                b"%5d|%-5d|%05d|%.3s\0",
                &[12, 12, u64::MAX, text],
                b"   12|12   |-0001|alp",
            ),
            (
                b"%ld|%lld|%lu|%llu|%zu\0",
                &[u64::MAX, 1 << 32, 1 << 33, 1 << 34, 1 << 35],
                b"-1|4294967296|8589934592|17179869184|34359738368",
            ),
            (b"%f|%g|%e\0", &[], b"1.250000|12.5|1.250000e-01"),
            (b"\0", &[], b""),
        ] {
            engine.write(format, pattern).unwrap();
            engine.write(destination, &[0xaa; 128]).unwrap();
            for (reg, &word) in [X2, X3, X4, X5, X6, X7].into_iter().zip(words) {
                engine.uc.reg_write(reg, word).unwrap();
            }
            engine.set_ret(destination).unwrap();
            engine.uc.reg_write(X1, format).unwrap();
            assert!(supports("sprintf"));
            call(&mut engine, "sprintf").unwrap();
            assert_eq!(engine.reg(0).unwrap(), expected.len() as u64);
            assert_eq!(
                engine.read(destination, expected.len() + 2).unwrap(),
                [expected, &[0, 0xaa]].concat()
            );
        }
    }

    #[test]
    fn vsprintf_reads_gp_and_vector_save_slots_then_stack() {
        let mut engine = Engine::new().unwrap();
        let format = engine.alloc_data(16, 1).unwrap();
        engine.write(format, b"%d:%g:%d:%g\0").unwrap();
        let destination = engine.alloc_data(32, 1).unwrap();
        let gp = engine.alloc_data(16, 16).unwrap();
        let fp = engine.alloc_data(32, 16).unwrap();
        let stack = engine.alloc_data(16, 8).unwrap();
        let list = engine.alloc_data(32, 8).unwrap();
        for (address, value) in [
            (gp + 8, u64::MAX),
            (fp + 16, 1.25_f64.to_bits()),
            (stack, 7),
            (stack + 8, 2.5_f64.to_bits()),
            (list, stack),
            (list + 8, gp + 16),
            (list + 16, fp + 32),
        ] {
            engine.write_u64(address, value).unwrap();
        }
        engine.write_u32(list + 24, (-8_i32) as u32).unwrap();
        engine.write_u32(list + 28, (-16_i32) as u32).unwrap();
        let original = engine.read(list, 32).unwrap();
        let expected = b"-1:1.25:7:2.5\0";
        engine.write(destination, &[0xaa; 32]).unwrap();
        assert!(supports("vsprintf"));
        assert_eq!(
            invoke(&mut engine, "vsprintf", destination, format, list),
            (expected.len() - 1) as u64
        );
        assert_eq!(engine.read(destination, expected.len()).unwrap(), expected);
        assert_eq!(engine.read(list, 32).unwrap(), original);
    }

    #[test]
    fn sprintf_rejects_budget_and_unmapped_nul_without_writing() {
        let mut engine = Engine::new().unwrap();
        let format = engine.alloc_data(32, 1).unwrap();
        let page = 0x7900_0000;
        engine
            .uc
            .mem_map(page, crate::PAGE, crate::Prot::READ | crate::Prot::WRITE)
            .unwrap();
        let destination = page + crate::PAGE - 1;
        engine.write(destination, &[0xaa]).unwrap();
        engine.set_ret(destination).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, format).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, 1).unwrap();
        engine.write(format, b"%16777216d\0").unwrap();
        assert!(
            matches!(call(&mut engine, "sprintf"), Err(Error::Allocation(reason)) if reason.contains("budget exceeded"))
        );
        engine.write(format, b"a\0").unwrap();
        assert!(matches!(
            call(&mut engine, "sprintf"),
            Err(Error::Unicorn(unicorn_engine::uc_error::WRITE_UNMAPPED))
        ));
        assert_eq!(engine.read(destination, 1).unwrap(), [0xaa]);
        assert_eq!(engine.reg(0).unwrap(), destination);
    }

    #[test]
    fn vsnprintf_crosses_to_stack_without_changing_caller_list() {
        let mut engine = Engine::new().unwrap();
        let format = engine.alloc_data(16, 1).unwrap();
        engine.write(format, b"%s:%d\0").unwrap();
        let text = engine.alloc_data(16, 1).unwrap();
        engine.write(text, b"event\0").unwrap();
        let destination = engine.alloc_data(32, 8).unwrap();
        let top = engine.alloc_data(64, 16).unwrap();
        engine.write_u64(top + 24, text).unwrap();

        let overflow = engine.alloc_data(16, 8).unwrap();
        let va = engine.alloc_data(32, 8).unwrap();
        engine.write_u64(overflow, (-7_i64) as u64).unwrap();
        engine.write_u64(va, overflow).unwrap();
        engine.write_u64(va + 8, top + 32).unwrap();
        engine.write(va + 24, &(-8_i32).to_le_bytes()).unwrap();
        for (register, value) in [
            (RegisterARM64::X0, destination),
            (RegisterARM64::X1, 32),
            (RegisterARM64::X2, format),
            (RegisterARM64::X3, va),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
        let original = engine.read(va, 32).unwrap();
        call(&mut engine, "vsnprintf").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 8);
        assert_eq!(engine.read(destination, 9).unwrap(), b"event:-7\0");
        assert_eq!(engine.read(va, 32).unwrap(), original);
        for offset in [-72_i32, -1] {
            engine.write(va + 24, &offset.to_le_bytes()).unwrap();
            engine.uc.reg_write(RegisterARM64::X0, destination).unwrap();
            assert!(matches!(
                call(&mut engine, "vsnprintf"),
                Err(Error::UnsupportedImport(_))
            ));
            assert_eq!(engine.read(destination, 9).unwrap(), b"event:-7\0");
        }
    }

    #[test]
    fn vsnprintf_uses_vector_slots_then_eight_byte_stack_slots() {
        let mut engine = Engine::new().unwrap();
        let format = b"%g:%d:%g:%g:%g:%g:%g:%e:%A:%lf:%d\0";
        let format_ptr = engine.alloc_data(format.len() as u64, 1).unwrap();
        engine.write(format_ptr, format).unwrap();
        let vectors = engine.alloc_data(128, 16).unwrap();
        for index in 0..8 {
            engine
                .write_u64(
                    vectors + index * 16,
                    (f64::from(index as u32) + 1.0).to_bits(),
                )
                .unwrap();
        }
        let overflow = engine.alloc_data(24, 8).unwrap();
        engine.write_u64(overflow, 42).unwrap();
        engine.write_u64(overflow + 8, 9.5_f64.to_bits()).unwrap();
        engine.write_u64(overflow + 16, 43).unwrap();
        let va = engine.alloc_data(32, 8).unwrap();
        engine.write_u64(va, overflow).unwrap();
        engine.write_u64(va + 16, vectors + 128).unwrap();
        engine.write(va + 28, &(-128_i32).to_le_bytes()).unwrap();
        let original = engine.read(va, 32).unwrap();
        let destination = engine.alloc_data(64, 8).unwrap();
        let expected = b"1:42:2:3:4:5:6:7.000000e+00:0X1P+3:9.500000:43";
        for capacity in [0_u64, 1, 6, 64] {
            engine.write(destination, &[0xaa; 64]).unwrap();
            for (register, value) in [
                (RegisterARM64::X0, destination),
                (RegisterARM64::X1, capacity),
                (RegisterARM64::X2, format_ptr),
                (RegisterARM64::X3, va),
            ] {
                engine.uc.reg_write(register, value).unwrap();
            }
            call(&mut engine, "vsnprintf").unwrap();
            assert_eq!(engine.reg(0).unwrap(), expected.len() as u64);
            let mut buffer = [0xaa; 64];
            if capacity != 0 {
                let written = expected.len().min(capacity as usize - 1);
                buffer[..written].copy_from_slice(&expected[..written]);
                buffer[written] = 0;
            }
            assert_eq!(engine.read(destination, 64).unwrap(), buffer);
            assert_eq!(engine.read(va, 32).unwrap(), original);
        }
    }

    #[test]
    fn stdin_page_fault_returns_written_prefix_and_keeps_unread_bytes() {
        use crate::syscall::Abi;
        use unicorn_engine::unicorn_const::Prot;
        let mut engine = Engine::new().unwrap();
        let file = data(&mut engine, "__sF").unwrap();
        let page = 0x7900_0000;
        let guard = page + crate::PAGE;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        engine.uc.mem_map(guard, crate::PAGE, Prot::READ).unwrap();
        engine.stdio.as_mut().unwrap().input.extend(b"abcdef");
        let errno = clocks::errno_cell(&engine).unwrap();
        clocks::set_errno(&mut engine, 77).unwrap();

        assert_eq!(invoke(&mut engine, "__sread", file, guard - 2, 6), 2);
        assert_eq!(engine.read(guard - 2, 2).unwrap(), b"ab");
        assert_eq!(engine.read(guard, 4).unwrap(), [0; 4]);
        assert_eq!(engine.read(errno, 4).unwrap(), 77u32.to_le_bytes());
        read_input(&mut engine, guard, 4, Abi::Raw).unwrap();
        assert_eq!(engine.reg(0).unwrap(), (-14_i64) as u64);
        assert_eq!(engine.read(errno, 4).unwrap(), 77u32.to_le_bytes());
        assert_eq!(invoke(&mut engine, "__sread", file, guard, 4), u64::MAX);
        assert_eq!(engine.read(errno, 4).unwrap(), 14u32.to_le_bytes());
        assert_eq!(invoke(&mut engine, "__sread", file, page, 6), 4);
        assert_eq!(engine.read(page, 4).unwrap(), b"cdef");
        assert_eq!(invoke(&mut engine, "__sread", file, guard, 4), 0);
    }

    #[test]
    fn java_stderr_interleaves_with_guest_writes_and_preserves_jni_state() {
        let mut engine = Engine::new().unwrap();
        let errno = clocks::errno_cell(&engine).unwrap();
        clocks::set_errno(&mut engine, 77).unwrap();
        engine.set_ret(0x1234_5678_ffff_0000).unwrap();
        assert_eq!(captured_stderr(&engine), b"");
        write_java_stderr(&mut engine, b"first\0").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0x1234_5678_ffff_0000);
        let buffer = engine.alloc_data(8, 8).unwrap();
        engine.write(buffer, b"next").unwrap();
        crate::files::write(&mut engine, 2, buffer, 4).unwrap();
        write_java_stderr(&mut engine, "末尾\n".as_bytes()).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 4);
        assert_eq!(engine.read(errno, 4).unwrap(), 77u32.to_le_bytes());
        assert_eq!(captured_stderr(&engine), "first\0next末尾\n".as_bytes());
        assert_eq!(engine.stdio.as_ref().unwrap().output[0], Vec::<u8>::new());
    }

    #[test]
    fn java_stderr_follows_fd_redirection_and_restoration_without_changing_jni_state() {
        let mut engine = Engine::new().unwrap();
        let saved = engine.descriptors.duplicate(2).unwrap().unwrap();
        let discard = engine.descriptors.open_null(1).unwrap();
        let readonly = engine.descriptors.open_null(0).unwrap();
        let errno = clocks::errno_cell(&engine).unwrap();
        clocks::set_errno(&mut engine, 77).unwrap();
        engine.set_ret(123).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 456).unwrap();
        for (source, bytes) in [
            (1, &b"stdout"[..]),
            (discard, b"discarded"),
            (readonly, b"rejected"),
            (saved, b"restored"),
        ] {
            assert_eq!(
                engine.descriptors.duplicate_to(source, 2, false),
                Ok(Some(2))
            );
            let result = write_java_stderr(&mut engine, bytes);
            if source == readonly {
                assert!(matches!(result, Err(Error::JavaLinkingUnavailable(_))));
            } else {
                result.unwrap();
            }
            assert_eq!(engine.reg(0).unwrap(), 123);
            assert_eq!(engine.reg(1).unwrap(), 456);
            assert_eq!(engine.read(errno, 4).unwrap(), 77u32.to_le_bytes());
        }
        assert_eq!(engine.stdio.as_ref().unwrap().output[0], b"stdout");
        assert_eq!(captured_stderr(&engine), b"restored");
    }

    #[test]
    fn java_stderr_rejects_closed_or_reused_fd_without_writing() {
        let mut engine = Engine::new().unwrap();
        write_java_stderr(&mut engine, b"before").unwrap();
        assert!(engine.descriptors.close(2));
        let errno = clocks::errno_cell(&engine).unwrap();
        clocks::set_errno(&mut engine, 77).unwrap();
        engine.set_ret(123).unwrap();
        for reused in [false, true] {
            if reused {
                assert_eq!(engine.descriptors.open_urandom(1).unwrap(), 2);
            }
            assert!(matches!(
                write_java_stderr(&mut engine, b"after"),
                Err(Error::JavaLinkingUnavailable(_))
            ));
            assert_eq!(captured_stderr(&engine), b"before");
            assert_eq!(engine.reg(0).unwrap(), 123);
            assert_eq!(engine.read(errno, 4).unwrap(), 77u32.to_le_bytes());
        }
    }

    #[test]
    fn stream_status_close_and_nonseekable_errors_are_stateful() {
        let mut engine = Engine::new().unwrap();
        let base = data(&mut engine, "__sF").unwrap();
        engine.write_u32(base + 16, 4 | 0x60).unwrap();
        assert_eq!(invoke(&mut engine, "feof", base, 0, 0), 1);
        assert_eq!(invoke(&mut engine, "ferror", base, 0, 0), 1);
        invoke(&mut engine, "clearerr", base, 0, 0);
        assert_eq!(engine.read(base + 16, 4).unwrap(), 4_u32.to_le_bytes());
        assert_eq!(invoke(&mut engine, "__sseek64", base, 0, 0), u64::MAX);
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 29_u32.to_le_bytes());
        assert_eq!(invoke(&mut engine, "__sclose", base, 0, 0), 0);
        assert_eq!(invoke(&mut engine, "__sread", base, 0, 0), u64::MAX);
        assert_eq!(engine.read(errno, 4).unwrap(), 9_u32.to_le_bytes());
        engine.set_ret(1).unwrap();
        assert!(matches!(
            call(&mut engine, "fileno"),
            Err(Error::GuestAbort(_))
        ));
    }

    #[test]
    fn guest_raw_write_callback_captures_output() {
        let mut engine = Engine::new().unwrap();
        let base = data(&mut engine, "__sF").unwrap();
        let buffer = engine.alloc_data(8, 8).unwrap();
        engine.write(buffer, b"abc").unwrap();
        let callback = engine.read_u64(base + FILE_SIZE + 80).unwrap();
        engine
            .uc
            .reg_write(RegisterARM64::X19, base + FILE_SIZE)
            .unwrap();
        engine.uc.reg_write(RegisterARM64::X20, callback).unwrap();
        engine.uc.reg_write(RegisterARM64::X21, buffer).unwrap();
        let words = [
            0xa9bf_7bfd,
            0xaa13_03e0,
            0xaa15_03e1,
            0xd280_0062,
            0xd63f_0280,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let address = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", address);
        engine
            .run_onload(&Module {
                name: "stdio.so".into(),
                base: address,
                size: 36,
            })
            .unwrap();
        assert_eq!(engine.stdio.as_ref().unwrap().output[0], b"abc");
    }
    #[test]
    fn raw_descriptor_calls_and_file_callbacks_share_lifetime_and_reused_fd_zero() {
        let mut engine = Engine::new().unwrap();
        let base = data(&mut engine, "__sF").unwrap();
        let buffer = engine.alloc_data(32, 8).unwrap();
        engine.write(buffer, b"ab").unwrap();
        engine.stdio.as_mut().unwrap().input.extend(b"ab");
        crate::files::read(&mut engine, 0, buffer, 2).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 2);
        assert_eq!(invoke(&mut engine, "__sread", base, buffer, 2), 0);
        crate::files::write(&mut engine, 1, buffer, 2).unwrap();
        assert_eq!(engine.stdio.as_ref().unwrap().output[0], b"ab");
        assert_eq!(invoke(&mut engine, "__sclose", base, 0, 0), 0);
        crate::files::read(&mut engine, 0, buffer, 0).unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::MAX);
        assert_eq!(engine.descriptors.open_urandom(0).unwrap(), 0);
        assert_eq!(invoke(&mut engine, "__sread", base, buffer, 16), 16);
        assert_ne!(engine.read(buffer, 16).unwrap(), [0; 16]);
        // FILE._file, rather than its cookie's index, is the authoritative descriptor.
        engine.write_u32(base + 20, 999).unwrap();
        assert_eq!(invoke(&mut engine, "__sread", base, buffer, 0), u64::MAX);
    }

    #[test]
    fn fopen_allocates_a_file_that_reaches_its_descriptor_and_fclose_releases_it() {
        let mut engine = Engine::new().unwrap();
        let path = engine.alloc_data(32, 1).unwrap();
        engine.write(path, b"/dev/urandom\0").unwrap();
        let mode = engine.alloc_data(8, 1).unwrap();
        engine.write(mode, b"rb\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, path).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, mode).unwrap();
        call(&mut engine, "fopen").unwrap();
        let file = engine.reg(0).unwrap();
        assert_ne!(file, 0);
        // The FILE must not alias one of the three standard-stream slots.
        let base = engine.stdio.as_ref().unwrap().base;
        assert!(file < base || file >= base + FILE_SIZE * 3);
        let fd = u32::from_le_bytes(engine.read(file + 20, 4).unwrap().try_into().unwrap());
        assert!(engine.descriptors.get(fd as i32).is_some());
        assert_eq!(engine.stdio.as_ref().unwrap().files.len(), 1);

        // A second fopen gets a distinct FILE object.
        engine.uc.reg_write(RegisterARM64::X0, path).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, mode).unwrap();
        call(&mut engine, "fopen").unwrap();
        let second = engine.reg(0).unwrap();
        assert_ne!(second, file);
        assert_eq!(engine.stdio.as_ref().unwrap().files.len(), 2);

        // fclose releases both the FILE entry and the descriptor.
        engine.uc.reg_write(RegisterARM64::X0, file).unwrap();
        call(&mut engine, "fclose").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        assert_eq!(engine.stdio.as_ref().unwrap().files.len(), 1);
        assert!(engine.descriptors.get(fd as i32).is_none());

        // Closing an unknown pointer reports EINVAL rather than corrupting a slot.
        engine.uc.reg_write(RegisterARM64::X0, 0x1234).unwrap();
        call(&mut engine, "fclose").unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::MAX);
    }

    #[test]
    fn fopen_reports_errno_for_unmodeled_paths_and_null_arguments() {
        let mut engine = Engine::new().unwrap();
        let mode = engine.alloc_data(8, 1).unwrap();
        engine.write(mode, b"rb\0").unwrap();
        // A null path or a null mode is EINVAL, not a host error.
        engine.uc.reg_write(RegisterARM64::X0, 0).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, mode).unwrap();
        call(&mut engine, "fopen").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        let path = engine.alloc_data(32, 1).unwrap();
        engine.write(path, b"/dev/urandom\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, path).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 0).unwrap();
        call(&mut engine, "fopen").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        // An unmodeled guest path is a host error, never a silent success.
        engine.write(path, b"/data/local/tmp/x\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, path).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, mode).unwrap();
        assert!(call(&mut engine, "fopen").is_err());
        // An unknown mode letter is likewise a host error.
        let bad = engine.alloc_data(8, 1).unwrap();
        engine.write(bad, b"z\0").unwrap();
        engine.uc.reg_write(RegisterARM64::X0, path).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, bad).unwrap();
        assert!(call(&mut engine, "fopen").is_err());
        assert!(engine.stdio.as_ref().unwrap().files.is_empty());
    }

    #[test]
    fn length_modifiers_narrow_the_argument_word() {
        use RegisterARM64::*;
        let mut engine = Engine::new().unwrap();
        let fmt = engine.alloc_data(64, 1).unwrap();
        let out = engine.alloc_data(64, 1).unwrap();
        // One long long, one long, one short and one char, all from x3..x6.
        for (text, expected) in [
            ("%lld", "-1"),
            ("%ld", "-1"),
            ("%hd", "-1"),
            ("%hhd", "-1"),
            ("%llu", "18446744073709551615"),
            ("%lu", "18446744073709551615"),
            ("%hu", "65535"),
            ("%hhu", "255"),
            ("%llx", "ffffffffffffffff"),
            ("%zu", "18446744073709551615"),
            ("%jd", "-1"),
            ("%td", "-1"),
            ("%qd", "-1"),
        ] {
            let mut format = text.as_bytes().to_vec();
            format.push(0);
            engine.write(fmt, &format).unwrap();
            for (reg, value) in [(X0, out), (X1, 64), (X2, fmt), (X3, u64::MAX)] {
                engine.uc.reg_write(reg, value).unwrap();
            }
            call(&mut engine, "snprintf").unwrap();
            let written = engine.reg(0).unwrap() as usize;
            assert_eq!(
                engine.read(out, written + 1).unwrap(),
                [expected.as_bytes(), &[0]].concat(),
                "{text}"
            );
        }
    }

    #[test]
    fn snprintf_handles_nulls_and_reads_sixth_argument_from_stack() {
        use RegisterARM64::*;
        let mut engine = Engine::new().unwrap();
        let fmt = engine.alloc_data(32, 1).unwrap();
        engine.write(fmt, b"%s %p %% %d%d%d%d\0").unwrap();
        let out = engine.alloc_data(32, 1).unwrap();
        let stack = engine.alloc_data(16, 16).unwrap();
        engine.write_u64(stack, 4).unwrap();
        for (reg, val) in [
            (X0, out),
            (X1, 32),
            (X2, fmt),
            (X3, 0),
            (X4, 0),
            (X5, 1),
            (X6, 2),
            (X7, 3),
            (SP, stack),
        ] {
            engine.uc.reg_write(reg, val).unwrap();
        }
        call(&mut engine, "snprintf").unwrap();
        assert_eq!(engine.read(out, 18).unwrap(), b"(null) 0x0 % 1234\0");
    }
}

#[cfg(test)]
mod fgets_tests {
    use super::*;
    fn run(e: &mut Engine, name: &str, args: &[u64]) -> Result<u64, Error> {
        for (i, value) in args.iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32), *value).unwrap();
        }
        call(e, name)?;
        e.reg(0)
    }
    #[test]
    fn fgets_lines_truncation_eof_sizes_and_invalid_pointers() {
        let mut e = Engine::new().unwrap();
        let file = data(&mut e, "__sF").unwrap();
        let buf = e.alloc_data(32, 8).unwrap();
        e.stdio.as_mut().unwrap().input.extend(b"ab\ncdef");
        assert_eq!(run(&mut e, "fgets", &[buf, 32, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 4).unwrap(), b"ab\n\0");
        assert_eq!(run(&mut e, "fgets", &[buf, 3, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 3).unwrap(), b"cd\0");
        assert_eq!(run(&mut e, "fgets", &[buf, 32, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 3).unwrap(), b"ef\0");
        assert_eq!(run(&mut e, "fgets", &[buf, 32, file]).unwrap(), 0);
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 1);
        assert_eq!(run(&mut e, "fgets", &[buf, 1, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 1).unwrap(), [0]);
        for size in [0, u64::from(u32::MAX)] {
            assert!(run(&mut e, "fgets", &[buf, size, file]).is_err());
        }
        assert!(run(&mut e, "fgets", &[buf, 32, 123]).is_err());
        assert!(run(&mut e, "fgets", &[0, 32, file]).is_err());
        let stub = e.import_stub("fgets").unwrap();
        assert_eq!(e.host_imports[&stub], "fgets");
    }
    #[test]
    fn fopen_fgets_fgets_fclose_share_a_file_cursor() {
        let mut e = Engine::new().unwrap();
        let path = e.alloc_data(32, 1).unwrap();
        let mode = e.alloc_data(4, 1).unwrap();
        let buf = e.alloc_data(32, 1).unwrap();
        e.mount_read_only(
            b"/guest",
            [(b"lines".to_vec(), std::sync::Arc::from(&b"one\ntwo\n"[..]))],
        )
        .unwrap();
        e.write(path, b"/guest/lines\0").unwrap();
        e.write(mode, b"r\0").unwrap();
        let file = run(&mut e, "fopen", &[path, mode]).unwrap();
        assert_ne!(file, 0);
        assert_eq!(run(&mut e, "fgets", &[buf, 32, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 5).unwrap(), b"one\n\0");
        assert_eq!(run(&mut e, "fgets", &[buf, 32, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 5).unwrap(), b"two\n\0");
        assert_eq!(run(&mut e, "fgets", &[buf, 32, file]).unwrap(), 0);
        assert_eq!(run(&mut e, "fclose", &[file]).unwrap(), 0);
        assert!(run(&mut e, "fgets", &[buf, 32, file]).is_err());
    }
    #[test]
    fn update_modes_support_both_directions_and_preserve_append_and_cloexec() {
        for (mode, initial, expected) in [
            ("r+be", 0, b"Zb".as_slice()),
            ("wb+", 0, b"Z".as_slice()),
            ("a+e", 2, b"abZ".as_slice()),
        ] {
            let mut e = Engine::new().unwrap();
            e.mount_writable(b"/guest").unwrap();
            e.seed_writable_file("/guest/file", b"ab").unwrap();
            let path = e.alloc_data(32, 1).unwrap();
            let flags = e.alloc_data(8, 1).unwrap();
            let buf = e.alloc_data(8, 1).unwrap();
            e.write(path, b"/guest/file\0").unwrap();
            e.write(flags, format!("{mode}\0").as_bytes()).unwrap();
            let file = run(&mut e, "fopen", &[path, flags]).unwrap();
            assert_ne!(file, 0);
            assert_eq!(run(&mut e, "ftello", &[file]).unwrap(), initial);
            assert_eq!(run(&mut e, "fseeko", &[file, 0, 0]).unwrap(), 0);
            e.write(buf, b"Z").unwrap();
            assert_eq!(run(&mut e, "fwrite", &[buf, 1, 1, file]).unwrap(), 1);
            assert_eq!(run(&mut e, "fseeko", &[file, 0, 0]).unwrap(), 0);
            let len = expected.len() as u64;
            assert_eq!(run(&mut e, "fread", &[buf, 1, len, file]).unwrap(), len);
            assert_eq!(e.read(buf, len as usize).unwrap(), expected);
            let fd = run(&mut e, "fileno", &[file]).unwrap() as i32;
            assert_eq!(
                e.descriptors.get(fd).unwrap().flags & 0x8_0000 != 0,
                mode.contains('e')
            );
            assert_eq!(run(&mut e, "fclose", &[file]).unwrap(), 0);
        }
    }
    #[test]
    fn seek_clears_eof_only_on_success_and_reports_status_instead_of_offset() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/guest").unwrap();
        e.seed_writable_file("/guest/file", b"abc").unwrap();
        let path = e.alloc_data(32, 1).unwrap();
        let mode = e.alloc_data(8, 1).unwrap();
        let buf = e.alloc_data(8, 1).unwrap();
        e.write(path, b"/guest/file\0").unwrap();
        e.write(mode, b"rb\0").unwrap();
        let file = run(&mut e, "fopen", &[path, mode]).unwrap();
        assert_eq!(run(&mut e, "fgets", &[buf, 8, file]).unwrap(), buf);
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 1);
        assert_eq!(
            run(&mut e, "fseeko", &[file, u64::MAX, 0]).unwrap(),
            u64::MAX
        );
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 1);
        assert_eq!(run(&mut e, "fseeko", &[file, 0, 0]).unwrap(), 0);
        assert_eq!(run(&mut e, "fgets", &[buf, 8, file]).unwrap(), buf);
        assert_eq!(run(&mut e, "fseeko", &[file, 1, 0]).unwrap(), 0);
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 0);
        assert_eq!(run(&mut e, "ftello", &[file]).unwrap(), 1);
        assert_eq!(run(&mut e, "fgets", &[buf, 8, file]).unwrap(), buf);
        assert_eq!(e.read(buf, 3).unwrap(), b"bc\0");
        assert_eq!(run(&mut e, "fseeko", &[file, 0, 3]).unwrap(), u64::MAX);
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 1);
        assert_eq!(run(&mut e, "fseeko", &[file, u64::MAX, 1]).unwrap(), 0);
        assert_eq!(run(&mut e, "ftello", &[file]).unwrap(), 2);
        assert_eq!(run(&mut e, "fclose", &[file]).unwrap(), 0);
    }
    #[test]
    fn block_reads_mark_end_after_partial_elements_and_keep_errors_distinct() {
        let mut e = Engine::new().unwrap();
        let file = data(&mut e, "__sF").unwrap();
        let buf = e.alloc_data(8, 1).unwrap();
        e.stdio.as_mut().unwrap().input.extend(b"abc");
        assert_eq!(run(&mut e, "fread", &[buf, 2, 2, file]).unwrap(), 1);
        assert_eq!(e.read(buf, 3).unwrap(), b"abc");
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 1);
        assert_eq!(run(&mut e, "ferror", &[file]).unwrap(), 0);
        run(&mut e, "clearerr", &[file]).unwrap();
        assert_eq!(run(&mut e, "fread", &[buf, 1, 0, file]).unwrap(), 0);
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 0);
        assert_eq!(run(&mut e, "fread", &[buf, 1, 1, file]).unwrap(), 0);
        assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 1);
    }
    #[test]
    fn block_io_errors_never_report_unsigned_failure_as_an_element_count() {
        let mut e = Engine::new().unwrap();
        let input = data(&mut e, "__sF").unwrap();
        let output = input + FILE_SIZE;
        let buf = e.alloc_data(8, 1).unwrap();
        let errno = clocks::errno_cell(&e).unwrap();
        for (op, file) in [("fread", output), ("fwrite", input)] {
            assert_eq!(run(&mut e, op, &[buf, 2, 1, file]).unwrap(), 0);
            assert_eq!(e.read(errno, 4).unwrap(), 9u32.to_le_bytes());
            assert_eq!(run(&mut e, "ferror", &[file]).unwrap(), 1);
            assert_eq!(run(&mut e, "feof", &[file]).unwrap(), 0);
            run(&mut e, "clearerr", &[file]).unwrap();
            assert_eq!(run(&mut e, op, &[buf, u64::MAX, 2, file]).unwrap(), 0);
            assert_eq!(e.read(errno, 4).unwrap(), 75u32.to_le_bytes());
            assert_eq!(run(&mut e, "ferror", &[file]).unwrap(), 1);
        }
    }
}
