//! The guest models a single process without set-ID transitions. Real,
//! effective and saved IDs coincide, but UID and GID are independent inputs.
use super::{Abi, Engine, Error};

pub(super) fn publish(e: &mut Engine, number: u64, base: u32, abi: Abi) -> Result<(), Error> {
    let id = match number {
        148 => e
            .application_uid
            .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?,
        149 => e
            .application_gid
            .ok_or_else(|| Error::DeviceProfile("missing application GID".into()))?,
        _ => unreachable!(),
    };
    // Linux writes the three user pointers in order, stopping on first fault.
    for i in base..base + 3 {
        let address = e.reg(i)?;
        if address.checked_add(4).is_none() {
            return abi.failure(e, 14);
        }
        match crate::libc_memory::access(e, address, 4, true) {
            Err(Error::Unicorn(
                unicorn_engine::uc_error::WRITE_UNMAPPED | unicorn_engine::uc_error::WRITE_PROT,
            )) => return abi.failure(e, 14),
            result => result?,
        }
        e.write(address, &id.to_le_bytes())?;
    }
    e.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn invoke(e: &mut Engine, number: u64, path: &str, addresses: [u64; 3]) -> Result<i64, Error> {
        let base = u32::from(path == "syscall");
        for (i, address) in addresses.into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32 + base), address)?;
        }
        if path == "svc" {
            let site = e.words_stub(&[0xd400_0001])?;
            e.uc.reg_write(RegisterARM64::PC, site + 4)?;
            e.uc.reg_write(RegisterARM64::X8, number)?;
            crate::syscall::interrupt(e, 2, &crate::scheduler::ResumeGate::default())?;
        } else {
            if base != 0 {
                e.set_ret(number)?;
            }
            e.dispatch_host_import(path)?;
        }
        Ok(e.reg(0)? as i64)
    }

    #[test]
    fn guest_identity_is_explicit_and_outputs_are_ordered_u32s() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(16, 8).unwrap();
        let args = [p, p + 4, p + 8];
        e.configure_application_uid(10123).unwrap();
        assert!(matches!(
            invoke(&mut e, 149, "svc", args),
            Err(Error::DeviceProfile(_))
        ));
        assert!(e.configure_application_gid(u32::MAX).is_err());
        e.configure_application_gid(12345).unwrap();
        assert!(e.configure_application_gid(456).is_err());
        for name in ["getgid", "getegid"] {
            e.dispatch_host_import(name).unwrap();
            assert_eq!(e.reg(0).unwrap(), 12345);
        }
        for (number, name, id) in [(148, "getresuid", 10123u32), (149, "getresgid", 12345u32)] {
            for path in [name, "syscall", "svc"] {
                e.write(p, &[0xff; 16]).unwrap();
                assert_eq!(invoke(&mut e, number, path, args).unwrap(), 0);
                assert_eq!(e.read(p, 12).unwrap(), id.to_le_bytes().repeat(3));
                assert_eq!(e.read(p + 12, 4).unwrap(), [0xff; 4]);
                e.write(p, &[0; 16]).unwrap();
                let result = invoke(&mut e, number, path, [p, 0, p + 8]).unwrap();
                if path == "svc" {
                    assert_eq!(result, -14);
                } else {
                    assert_eq!(result, -1);
                    assert_eq!(
                        e.read(crate::clocks::errno_cell(&e).unwrap(), 4).unwrap(),
                        14u32.to_le_bytes()
                    );
                }
                assert_eq!(e.read(p, 4).unwrap(), id.to_le_bytes());
                assert_eq!(e.read(p + 8, 4).unwrap(), [0; 4]);
            }
        }
    }
}
