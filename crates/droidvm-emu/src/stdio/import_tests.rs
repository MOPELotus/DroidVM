use super::{data, Engine, Error, FILE_SIZE};
use crate::{clocks, reg_x};

fn invoke(e: &mut Engine, name: &str, args: &[u64]) -> Result<u64, Error> {
    let stub = e.import_stub(name)?;
    e.with_execution(256, |e, hooks| {
        for (i, &arg) in args.iter().enumerate() {
            e.uc.reg_write(reg_x(i as u32), arg)?;
        }
        e.execute_entry(hooks, stub, 256)?;
        e.check_guest_return(256)
    })?;
    e.reg(0)
}

#[test]
fn lp64_imports_use_a_shared_stream_position() -> Result<(), Error> {
    let mut e = Engine::new()?;
    e.mount_writable(b"/guest")?;
    let path = e.alloc_data(32, 1)?;
    let mode = e.alloc_data(8, 1)?;
    e.write(path, b"/guest/demo\0")?;
    e.write(mode, b"w+\0")?;
    let file = invoke(&mut e, "fopen64", &[path, mode])?;
    assert_ne!(file, 0);
    assert_eq!(invoke(&mut e, "fwrite", &[path, 1, 6, file])?, 6);
    assert_eq!(invoke(&mut e, "fflush", &[file])?, 0);
    for (seek, tell, offset) in [
        ("fseeko", "ftello", 5),
        ("fseek", "ftell", 1),
        ("fseeko64", "ftello64", 4),
    ] {
        assert_eq!(invoke(&mut e, seek, &[file, offset, 0])?, 0);
        assert_eq!(invoke(&mut e, tell, &[file])?, offset);
    }
    assert_eq!(invoke(&mut e, "fclose", &[file])?, 0);
    Ok(())
}

#[test]
fn flushing_a_read_only_stream_reports_ebadf_without_affecting_outputs() -> Result<(), Error> {
    let mut e = Engine::new()?;
    let input = data(&mut e, "__sF")?;
    for name in ["fflush", "fflush_unlocked"] {
        clocks::set_errno(&mut e, 0)?;
        assert_eq!(invoke(&mut e, name, &[input])? as i32, -1);
        assert_eq!(e.read(clocks::errno_cell(&e)?, 4)?, 9u32.to_le_bytes());
        assert_eq!(invoke(&mut e, name, &[input + FILE_SIZE])?, 0);
        assert_eq!(invoke(&mut e, name, &[0])?, 0);
    }
    Ok(())
}

#[test]
fn incomplete_formats_fail_before_touching_the_guest_destination() -> Result<(), Error> {
    let mut e = Engine::new()?;
    let fmt = e.alloc_data(8, 1)?;
    let out = e.alloc_data(8, 1)?;
    let input = e.alloc_data(8, 1)?;
    e.write(fmt, b"%\0")?;
    e.write(out, b"intact\0")?;
    e.write(input, b"42\0")?;
    for (name, args, reason) in [
        ("snprintf", [out, 8, fmt], "printf trailing %"),
        (
            "sscanf",
            [input, fmt, out],
            "sscanf invalid or unsupported conversion",
        ),
    ] {
        let result = invoke(&mut e, name, &args);
        assert!(
            matches!(&result, Err(Error::UnsupportedImport(msg)) if msg==reason),
            "{result:?}"
        );
        assert_eq!(e.read(out, 7)?, b"intact\0");
    }
    Ok(())
}
