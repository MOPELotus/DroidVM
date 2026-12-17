use unicorn_engine::unicorn_const::{Arch, Mode, Prot};
use unicorn_engine::{RegisterARM64, Unicorn};

#[test]
fn exclusive_monitor() {
    // movz x2,#0x2000; ldaxr x0,[x2]; stlxr w10,x0,[x2]; ret
    let words: [u32; 4] = [0xd284_0002, 0xc85f_fc40, 0xc811_fc40, 0xd65f_03c0];
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x2000, Prot::ALL).unwrap();
    let mut bytes = Vec::new();
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    uc.mem_write(0x1000, &bytes).unwrap();
    uc.reg_write(RegisterARM64::SP, 0x2800).unwrap();
    uc.reg_write(RegisterARM64::X30, 0x1800).unwrap();
    uc.emu_start(0x1000, 0x1800, 0, 100).unwrap();
    let w10 = uc.reg_read(RegisterARM64::X10).unwrap();
    assert_eq!(w10, 0);
}
