//! Android 16 bionic `rand` and `random` share one `NetBSD TYPE_3` generator
//! per process. One import completes before the next guest scheduling point.
//! No external state buffers (`initstate` or `setstate`) are admitted here.
//! This deterministic state is separate from the OS-backed entropy APIs.

use crate::{Engine, Error};

const DEGREE: usize = 31;
const SEPARATION: usize = 3;

pub(crate) struct Store {
    words: [u32; DEGREE],
    rear: usize,
}

impl Default for Store {
    fn default() -> Self {
        // The initial table in bionic's random.c is the warmed seed-1 state.
        Self::seeded(1)
    }
}

impl Store {
    fn seeded(seed: u32) -> Self {
        let mut state = Self {
            words: [0; DEGREE],
            rear: 0,
        };
        state.words[0] = seed;
        // The unsigned seed is assigned to a 32-bit C int before the first
        // Park-Miller step. Use a widened product and the positive residue
        // range 1..=INT_MAX. In particular, zero is not replaced with one.
        let mut value = i64::from(seed as i32);
        for slot in &mut state.words[1..] {
            value = (value * 16_807 - 1).rem_euclid(i64::from(i32::MAX)) + 1;
            *slot = value as u32;
        }
        for _ in 0..(10 * DEGREE) {
            state.draw();
        }
        state
    }

    fn draw(&mut self) -> u32 {
        let front = (self.rear + SEPARATION) % DEGREE;
        let sum = self.words[front].wrapping_add(self.words[self.rear]);
        self.words[front] = sum;
        self.rear = (self.rear + 1) % DEGREE;
        sum >> 1
    }
}

pub(crate) fn supports(name: &str) -> bool {
    matches!(name, "rand" | "srand" | "random" | "srandom")
}

pub(crate) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    match name {
        "rand" | "random" => {
            let result = e.libc_rand.draw();
            e.set_ret(u64::from(result))
        }
        "srand" | "srandom" => {
            e.libc_rand = Store::seeded(e.reg(0)? as u32);
            Ok(()) // void
        }
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clocks, tls, Module, RegisterARM64};

    // Vectors from the source selected by android-16.0.0_r1 libc/Android.bp:
    // upstream-netbsd/common/lib/libc/stdlib/random.c (SHA-256
    // 568d7659fb4b44570f826b0a6bd2bdfab2b83bd776f62ad07313e9c91092941b).
    // Compiled the unmodified generator body with Clang 18 -O2 -fwrapv,
    // separate symbol names and no host PRNG. FNV-1a over 4096 successive
    // little-endian u32 outputs covers both pointer wraps many times.
    fn fingerprint(mut stream: Store) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for _ in 0..4096 {
            let value = stream.draw();
            assert!(i32::try_from(value).is_ok());
            for byte in value.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        hash
    }

    #[test]
    fn initial_table_and_unsigned_seed_vectors_match_android_source() {
        assert_eq!(fingerprint(Store::default()), 0x135a_7a2a_f9ae_7919);
        for (seed, expected) in [
            (0, 0xbb4c_eab1_f45a_b833),
            (1, 0x135a_7a2a_f9ae_7919),
            (2, 0xc064_3f93_4749_71e7),
            (42, 0x5999_b11c_35d9_6d68),
            (0x7fff_ffff, 0x1468_f94b_7733_93df),
            (0x8000_0000, 0x07da_15a5_762d_f5cc),
            (0xdead_beef, 0xa4ac_0a3b_8b25_54c8),
            (u32::MAX, 0x84f1_c927_35a6_6723),
        ] {
            assert_eq!(fingerprint(Store::seeded(seed)), expected, "seed {seed:#x}");
        }
    }

    fn draw(e: &mut Engine, name: &str) -> u64 {
        call(e, name).unwrap();
        e.reg(0).unwrap()
    }

    #[test]
    fn both_apis_share_state_across_threads_but_not_engines_and_leave_errno_untouched() {
        let mut e = Engine::new().unwrap();
        let mut other = Engine::new().unwrap();
        assert_eq!(draw(&mut e, "rand"), 1_804_289_383);
        tls::install_test_context(&mut e, 2);
        clocks::set_errno(&mut e, 77).unwrap();
        assert_eq!(draw(&mut e, "random"), 846_930_886);
        e.set_ret(0xffff_ffff_0000_0000).unwrap();
        call(&mut e, "srand").unwrap();
        assert_eq!(draw(&mut e, "random"), 2_059_215_011);
        assert_eq!(draw(&mut e, "rand"), 2_052_119_187);
        e.set_ret(0).unwrap();
        call(&mut e, "srandom").unwrap();
        assert_eq!(draw(&mut e, "rand"), 2_059_215_011);
        e.set_ret(u64::MAX).unwrap();
        call(&mut e, "srandom").unwrap();
        assert_eq!(draw(&mut e, "rand"), 254_925_627);
        assert_eq!(
            e.read(tls::errno_address(&e).unwrap(), 4).unwrap(),
            77_u32.to_le_bytes()
        );
        assert_eq!(draw(&mut other, "random"), 1_804_289_383);
    }

    #[test]
    fn external_state_and_unrelated_random_apis_are_not_silently_consumed() {
        let mut e = Engine::new().unwrap();
        for name in ["initstate", "setstate", "rand_r", "arc4random"] {
            assert!(!supports(name));
            assert!(matches!(
                call(&mut e, name),
                Err(Error::UnsupportedImport(_))
            ));
        }
        assert_eq!(draw(&mut e, "rand"), 1_804_289_383);
    }

    #[test]
    fn guest_mixes_all_four_imports_and_restarts_the_shared_stream() {
        let mut e = Engine::new().unwrap();
        for (reg, name) in [
            (RegisterARM64::X20, "srand"),
            (RegisterARM64::X21, "random"),
            (RegisterARM64::X22, "rand"),
            (RegisterARM64::X23, "srandom"),
        ] {
            let ptr = e.import_stub(name).unwrap();
            e.uc.reg_write(reg, ptr).unwrap();
        }
        let words = [
            0xa9bf_7bfd,
            0x5280_0540,
            0xd63f_0280, // srand(42)
            0xd63f_02a0,
            0xaa00_03f8, // x24 = random()
            0xd63f_02c0,
            0xaa00_03f9, // x25 = rand()
            0x5280_0540,
            0xd63f_02e0, // srandom(42)
            0xd63f_02c0,
            0xaa00_03fa, // x26 = rand()
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = e.words_stub(&words).unwrap();
        e.export("JNI_OnLoad", base);
        e.run_onload(&Module {
            name: "libc-rand.so".into(),
            base,
            size: words.len() as u64 * 4,
        })
        .unwrap();
        assert_eq!(e.reg(24).unwrap(), 71_876_166);
        assert_eq!(e.reg(25).unwrap(), 708_592_740);
        assert_eq!(e.reg(26).unwrap(), 71_876_166);
    }
}
