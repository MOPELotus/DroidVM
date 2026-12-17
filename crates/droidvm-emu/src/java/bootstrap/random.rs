// Android 16 Random.java:336–383, 800–804, 856–865.
use super::{art_offsets, class_not_found::serial_fields, class_value::store, unsafe_singleton};
use crate::java::{
    constructors::{assign, class_value::construct_on},
    fields::Operand,
    instances::Construction,
    system_clock,
    values::Value,
};
use crate::{Engine, Error};
pub(in crate::java) const OWNER: &str = "java/util/Random";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicLong;";
const MULT: i64 = 0x0005_deec_e66d;
const MASK: i64 = (1 << 48) - 1;
const INITIAL: i64 = 8_682_522_807_148_012;
const UNIQUE: i64 = 1_181_783_497_276_652_981;

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let unique = e.new_atomic_long(INITIAL)?;
    store(
        e,
        OWNER,
        "seedUniquifier",
        ATOMIC,
        Operand::Reference(unique),
    )?;
    let serial = serial_fields(
        e,
        OWNER,
        &[
            ("seed", "J"),
            ("nextNextGaussian", "D"),
            ("haveNextNextGaussian", "Z"),
        ],
    )?;
    store(
        e,
        OWNER,
        "serialPersistentFields",
        "[Ljava/io/ObjectStreamField;",
        Operand::Reference(serial),
    )?;
    let singleton = unsafe_singleton::get(e, OWNER)?;
    store(
        e,
        OWNER,
        "unsafe",
        "Ljdk/internal/misc/Unsafe;",
        Operand::Reference(singleton),
    )?;
    let offset = art_offsets::offset(e, OWNER, "seed", ATOMIC)?;
    store(e, OWNER, "seedOffset", "J", Operand::Wide(offset))
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid managed Random seed".into())
}
fn default_seed(e: &mut Engine) -> Result<i64, Error> {
    let Value::Reference(id) =
        e.java_methods.classes[OWNER].fields[&("seedUniquifier".into(), ATOMIC.into())]
    else {
        return Err(invalid());
    };
    let time = system_clock::sample_engine(e, "nanoTime")? as i64;
    loop {
        let current = e.atomic_long_value(id)?;
        let next = current.wrapping_mul(UNIQUE);
        if e.atomic_long_compare_and_set(id, current, next)? {
            return Ok(next ^ time);
        }
    }
}

impl Engine {
    /// Android libcore pseudorandom generator. None uses a VM-local seed
    /// sequence and the monotonic clock. Not suitable for secrets.
    pub fn new_java_random(&mut self, seed: Option<i64>) -> Result<u64, Error> {
        create(self, None, seed)
    }
    /// Unbounded `java.util.Random.nextInt()` on a base-class instance.
    pub fn java_random_next_int(&mut self, id: u64) -> Result<i32, Error> {
        self.java_random_next_bits(id, 32)
    }
    fn java_random_next_bits(&mut self, id: u64, bits: u32) -> Result<i32, Error> {
        let Some(&Value::Reference(state)) = self
            .java_instances
            .values
            .get(&id)
            .filter(|obj| obj.class == OWNER && obj.construction == Construction::Complete)
            .and_then(|obj| {
                obj.fields
                    .get(&(OWNER.into(), "seed".into(), ATOMIC.into()))
            })
        else {
            return Err(invalid());
        };
        loop {
            let old = self.atomic_long_value(state)?;
            let next = old.wrapping_mul(MULT).wrapping_add(11) & MASK;
            if self.atomic_long_compare_and_set(state, old, next)? {
                return Ok((next >> (48 - bits)) as i32);
            }
        }
    }
}

pub(in crate::java) fn initialize_random(
    e: &mut Engine,
    receiver: u64,
    seed: Option<i64>,
) -> Result<(), Error> {
    construct_on(e, &[OWNER], Some(receiver), |e, id, _| {
        let value = match seed {
            Some(v) => v,
            None => default_seed(e)?,
        };
        let state = e.new_atomic_long((value ^ MULT) & MASK)?;
        assign(e, id, OWNER, "seed", ATOMIC, Value::Reference(state))
    })
    .map(|_| ())
}
fn create(e: &mut Engine, receiver: Option<u64>, seed: Option<i64>) -> Result<u64, Error> {
    let id = match receiver {
        Some(id) => id,
        None => crate::java::instances::allocate(e, OWNER, "Ljava/util/Random;")?,
    };
    let result = initialize_random(e, id, seed).map(|()| id);
    if receiver.is_none() && result.is_err() {
        e.java_instances.discard_unpublished(id);
    }
    result
}
use crate::java::bytecode::{Register, Returned};
use droidvm_apk::dex::Method;
const SDK: &[(&str, &str)] = &[
    ("<init>", "()V"),
    ("<init>", "(J)V"),
    ("nextInt", "()I"),
    ("nextInt", "(I)I"),
    ("nextLong", "()J"),
    ("nextBoolean", "()Z"),
    ("nextFloat", "()F"),
    ("nextDouble", "()D"),
    ("nextBytes", "([B)V"),
    ("setSeed", "(J)V"),
];
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { SDK } else { &[] })
        .iter()
        .map(|&(n, d)| Method {
            name: n.into(),
            descriptor: d.into(),
            access_flags: if n == "setSeed" { 0x21 } else { 1 },
            code: None,
        })
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if !definitions(owner).any(|m| m.name == name && m.descriptor == desc) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == if name == "setSeed" { 0x21 } else { 1 }
                    && m.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}
pub(in crate::java) fn constructor(
    e: &mut Engine,
    receiver: Option<u64>,
    desc: &str,
    args: &[Register],
) -> Result<u64, Error> {
    let seed = match (desc, args) {
        ("()V", []) => None,
        ("(J)V", [Register::Word(lo), Register::Word(hi)]) => {
            Some((u64::from(*lo) | (u64::from(*hi) << 32)) as i64)
        }
        _ => return Err(invalid()),
    };
    create(e, receiver, seed)
}
fn fill_bytes(e: &mut Engine, id: u64, arg: &Register) -> Result<(), Error> {
    let array = match arg {
        Register::Reference(id) => *id,
        Register::Word(0) => 0,
        _ => return Err(invalid()),
    };
    if array == 0 {
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::null_with_message(e, "bytes == null")?,
        });
    }
    let len = crate::java::arrays::byte_slice_mut(e, array)?.len();
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        let word = e.java_random_next_int(id)?.to_le_bytes();
        let take = (len - bytes.len()).min(4);
        bytes.extend_from_slice(&word[..take]);
    }
    crate::java::arrays::byte_slice_mut(e, array)?.copy_from_slice(&bytes);
    Ok(())
}

// nextFloat and nextDouble convert at most 24 and 53 significant bits, respectively.
#[allow(clippy::cast_precision_loss)]
pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    // All methods require a fully constructed exact base receiver.
    let obj = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    if obj.class != OWNER || obj.construction != Construction::Complete {
        return Err(invalid());
    }
    let Some(Value::Reference(state)) =
        obj.fields
            .get(&(OWNER.into(), "seed".into(), ATOMIC.into()))
    else {
        return Err(invalid());
    };
    let state = *state;
    e.atomic_long_value(state)?;
    match (desc, args) {
        ("()J", []) => {
            let hi = i64::from(e.java_random_next_bits(id, 32)?);
            let lo = i64::from(e.java_random_next_bits(id, 32)?);
            return Ok(Returned::Wide(hi.wrapping_shl(32).wrapping_add(lo) as u64));
        }
        ("()Z", []) => return Ok(Returned::Word(e.java_random_next_bits(id, 1)? as u32)),
        ("()F", []) => {
            return Ok(Returned::Word(
                (e.java_random_next_bits(id, 24)? as f32 * (1.0 / 16_777_216.0)).to_bits(),
            ))
        }
        ("()D", []) => {
            let hi = i64::from(e.java_random_next_bits(id, 26)?);
            let lo = i64::from(e.java_random_next_bits(id, 27)?);
            return Ok(Returned::Wide(
                (((hi << 27) + lo) as f64 * (1.0 / 9_007_199_254_740_992.0)).to_bits(),
            ));
        }
        ("(J)V", [Register::Word(lo), Register::Word(hi)]) => {
            let seed = (u64::from(*lo) | u64::from(*hi) << 32) as i64;
            loop {
                let old = e.atomic_long_value(state)?;
                if e.atomic_long_compare_and_set(state, old, (seed ^ MULT) & MASK)? {
                    break;
                }
            }
            assign(
                e,
                id,
                OWNER,
                "haveNextNextGaussian",
                "Z",
                Value::Boolean(false),
            )?;
            return Ok(Returned::Void);
        }
        ("([B)V", [arg]) => {
            fill_bytes(e, id, arg)?;
            return Ok(Returned::Void);
        }
        _ => {}
    }
    let value = match (desc, args) {
        ("()I", []) => e.java_random_next_int(id)?,
        ("(I)I", [Register::Word(bound)]) => {
            let bound = *bound as i32;
            if bound <= 0 {
                return Err(Error::UncaughtJavaException {
                    object: crate::java::constructors::throwable::argument_with_message(
                        e,
                        "bound must be positive",
                    )?,
                });
            }
            let m = bound - 1;
            let mut u = e.java_random_next_bits(id, 31)?;
            if bound & m == 0 {
                ((i64::from(bound) * i64::from(u)) >> 31) as i32
            } else {
                loop {
                    let r = u % bound;
                    if u.wrapping_sub(r).wrapping_add(m) >= 0 {
                        break r;
                    }
                    u = e.java_random_next_bits(id, 31)?;
                }
            }
        }
        _ => return Err(invalid()),
    };
    Ok(Returned::Word(value as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seeded_sequences_match_java_and_leave_the_default_seed_untouched() {
        let mut e = Engine::new().unwrap();
        for (seed, expected) in [
            (0, [-1_155_484_576, -723_955_400, 1_033_096_058]),
            (-1, [1_155_099_827, 1_887_904_451, 52_699_159]),
            (i64::MIN, [-1_155_484_576, -723_955_400, 1_033_096_058]),
            (42, [-1_170_105_035, 234_785_527, -1_360_544_799]),
        ] {
            let id = e.new_java_random(Some(seed)).unwrap();
            for value in expected {
                assert_eq!(e.java_random_next_int(id).unwrap(), value);
            }
        }
        let fields = &e.java_methods.classes[OWNER].fields;
        assert_eq!(fields[&("seedOffset".into(), "J".into())], Value::Long(8));
        let Value::Reference(unique) = fields[&("seedUniquifier".into(), ATOMIC.into())] else {
            panic!()
        };
        assert_eq!(e.atomic_long_value(unique).unwrap(), INITIAL);
        assert!(e.java_random_next_int(unique).is_err());
        let before = system_clock::sample("nanoTime").unwrap();
        let id = e.new_java_random(None).unwrap();
        let after = system_clock::sample("nanoTime").unwrap();
        let next = INITIAL.wrapping_mul(UNIQUE);
        assert_eq!(e.atomic_long_value(unique).unwrap(), next);
        let Value::Reference(state) =
            e.java_instances.values[&id].fields[&(OWNER.into(), "seed".into(), ATOMIC.into())]
        else {
            panic!()
        };
        let time = ((e.atomic_long_value(state).unwrap() ^ MULT ^ next) & MASK) as u64;
        assert!(time.wrapping_sub(before) & MASK as u64 <= after - before);
    }
}

#[cfg(test)]
mod regression {
    use super::*;
    use std::time::Duration;
    fn word(e: &mut Engine, id: u64, bound: i32) -> i32 {
        let Returned::Word(v) = invoke(e, id, "(I)I", &[Register::Word(bound as u32)]).unwrap()
        else {
            panic!()
        };
        v as i32
    }
    fn state(e: &mut Engine, id: u64) -> i64 {
        let Value::Reference(seed) =
            e.java_instances.values[&id].fields[&(OWNER.into(), "seed".into(), ATOMIC.into())]
        else {
            panic!()
        };
        e.atomic_long_value(seed).unwrap()
    }
    #[test]
    fn bounded_vectors_rejection_and_invalid_bounds_preserve_position() {
        let mut e = Engine::new().unwrap();
        for bound in [-1, 0, 1, 2, 3, 16, 100_000, 1_073_741_825, i32::MAX] {
            let id = e.new_java_random(Some(0)).unwrap();
            let mut reference = (MULT as u64) & MASK as u64;
            for _ in 0..64 {
                let before = state(&mut e, id);
                if bound <= 0 {
                    assert!(matches!(
                        invoke(&mut e, id, "(I)I", &[Register::Word(bound as u32)]),
                        Err(Error::UncaughtJavaException { .. })
                    ));
                    assert_eq!(state(&mut e, id), before);
                    continue;
                }
                let expected = loop {
                    reference =
                        (reference.wrapping_mul(MULT as u64).wrapping_add(11)) & MASK as u64;
                    let u = (reference >> 17) as i64;
                    if (bound as u32).is_power_of_two() {
                        break ((i64::from(bound) * u) >> 31) as i32;
                    }
                    let rem = u % i64::from(bound);
                    if u - rem + i64::from(bound) - 1 <= i64::from(i32::MAX) {
                        break rem as i32;
                    }
                };
                assert_eq!(word(&mut e, id, bound), expected);
                assert_eq!(state(&mut e, id), reference as i64);
            }
        }
        let id = e.new_java_random(Some(0)).unwrap();
        assert_eq!(word(&mut e, id, 100_000), 41_360);
        let id = e.new_java_random(Some(0)).unwrap();
        assert_eq!(
            invoke(&mut e, id, "()J", &[]).unwrap(),
            Returned::Wide(-4_962_768_465_676_381_896_i64 as u64)
        );
        let id = e.new_java_random(Some(0)).unwrap();
        for n in [
            -1_155_484_576,
            -723_955_400,
            1_033_096_058,
            -1_690_734_402,
            -1_557_280_266,
        ] {
            assert_eq!(e.java_random_next_int(id).unwrap(), n);
        }
    }
    #[test]
    fn guest_clock_uniquifier_is_vm_local_and_failures_do_not_advance_it() {
        let mut sequences = Vec::new();
        for _ in 0..2 {
            let mut e = Engine::new().unwrap();
            e.configure_clock(Duration::from_secs(100), Duration::from_nanos(123_456_789))
                .unwrap();
            assert_eq!(
                system_clock::sample_engine(&e, "nanoTime").unwrap(),
                123_456_789
            );
            let mut unique = INITIAL;
            let mut outputs = Vec::new();
            for _ in 0..3 {
                let id = e.new_java_random(None).unwrap();
                unique = unique.wrapping_mul(UNIQUE);
                assert_eq!(state(&mut e, id), (unique ^ 0x075b_cd15 ^ MULT) & MASK);
                outputs.push(e.java_random_next_int(id).unwrap());
            }
            sequences.push(outputs);
        }
        assert_eq!(sequences[0], sequences[1]);
        let mut e = Engine::new().unwrap();
        let id = e.new_java_random(Some(0)).unwrap();
        let before = state(&mut e, id);
        e.configure_clock(Duration::ZERO, Duration::from_secs(i64::MAX as u64))
            .unwrap();
        assert!(e.new_java_random(None).is_err());
        let Value::Reference(unique) =
            e.java_methods.classes[OWNER].fields[&("seedUniquifier".into(), ATOMIC.into())]
        else {
            panic!()
        };
        assert_eq!(e.atomic_long_value(unique).unwrap(), INITIAL);
        assert_eq!(state(&mut e, id), before);
    }
    #[test]
    fn reset_bytes_float_bits_and_independent_receivers() {
        let mut e = Engine::new().unwrap();
        let a = e.new_java_random(Some(123)).unwrap();
        let b = e.new_java_random(Some(123)).unwrap();
        for _ in 0..20 {
            assert_eq!(
                e.java_random_next_int(a).unwrap(),
                e.java_random_next_int(b).unwrap()
            );
        }
        assign(
            &mut e,
            a,
            OWNER,
            "haveNextNextGaussian",
            "Z",
            Value::Boolean(true),
        )
        .unwrap();
        invoke(&mut e, a, "(J)V", &[Register::Word(123), Register::Word(0)]).unwrap();
        let fresh = e.new_java_random(Some(123)).unwrap();
        assert_eq!(
            e.java_random_next_int(a).unwrap(),
            e.java_random_next_int(fresh).unwrap()
        );
        assert_eq!(
            e.java_instances.values[&a].fields
                [&(OWNER.into(), "haveNextNextGaussian".into(), "Z".into())],
            Value::Boolean(false)
        );
        for len in [0, 1, 3, 4, 5, 7, 8, 9] {
            let id = e.new_java_random(Some(0)).unwrap();
            let control = e.new_java_random(Some(0)).unwrap();
            let array = e.new_byte_array(&vec![0; len]).unwrap();
            invoke(&mut e, id, "([B)V", &[Register::Reference(array)]).unwrap();
            let mut expected = Vec::new();
            for _ in 0..len.div_ceil(4) {
                expected.extend_from_slice(&e.java_random_next_int(control).unwrap().to_le_bytes());
            }
            expected.truncate(len);
            assert_eq!(
                crate::java::arrays::primitive_bytes(&e, array).unwrap(),
                expected
            );
            assert_eq!(state(&mut e, id), state(&mut e, control));
        }
        let id = e.new_java_random(Some(0)).unwrap();
        assert!(matches!(
            invoke(&mut e, id, "([B)V", &[Register::Word(0)]),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert_eq!(
            invoke(&mut e, id, "()F", &[]).unwrap(),
            Returned::Word(0.730_967_76_f32.to_bits())
        );
        let id = e.new_java_random(Some(0)).unwrap();
        assert_eq!(
            invoke(&mut e, id, "()D", &[]).unwrap(),
            Returned::Wide(0.730_967_787_376_657_f64.to_bits())
        );
    }
}

// Fixed oracle: Zulu 21.0.11+10-LTS, JdkReference.java (scratch/jdk-reference).
#[cfg(test)]
mod jdk_reference_tests {
    use super::*;
    #[test]
    #[allow(clippy::too_many_lines)] // Literal JDK transcript, in call order.
    fn jdk21_random_mixed_sequences_bounds_and_rejection() {
        let mut e = Engine::new().unwrap();
        let mut id = 0;
        // B = construct; R = setSeed after a draw; E = invalid bound.
        let transcript: &[(&str, i64, u64)] = &[
            ("B", 0, 0),
            ("()I", 0, 3_139_482_720),
            ("()I", 0, 3_571_011_896),
            ("()I", 0, 1_033_096_058),
            ("()I", 0, 2_604_232_894),
            ("()I", 0, 2_737_687_030),
            ("()I", 0, 1_327_362_106),
            ("()I", 0, 2_364_108_983),
            ("()I", 0, 502_539_523),
            ("()I", 0, 2_566_437_438),
            ("()I", 0, 3_356_665_709),
            ("B", 0, 0),
            ("(I)I", 100_000, 41_360),
            ("()J", 0, 15_337_379_307_980_049_274),
            ("B", 0, 0),
            ("()J", 0, 13_483_975_608_033_169_720),
            ("B", 0, 0),
            ("()I", 0, 3_139_482_720),
            ("()I", 0, 3_571_011_896),
            ("()I", 0, 1_033_096_058),
            ("()I", 0, 2_604_232_894),
            ("()I", 0, 2_737_687_030),
            ("()J", 0, 5_700_976_833_288_827_063),
            ("()J", 0, 2_158_390_814_503_909_950),
            ("()J", 0, 14_416_769_445_190_815_019),
            ("()J", 0, 4_662_897_195_779_605_027),
            ("()J", 0, 11_308_513_706_207_253_295),
            ("(I)I", 100_000, 88_844),
            ("(I)I", 2, 1),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()F", 0, 1_052_534_608),
            ("()F", 0, 1_041_637_052),
            ("()F", 0, 1_060_406_869),
            ("()F", 0, 1_019_108_832),
            ("()F", 0, 984_989_696),
            ("()D", 0, 4_603_099_813_478_851_706),
            ("()D", 0, 4_606_862_544_877_972_419),
            ("()D", 0, 4_592_193_768_113_781_944),
            ("()D", 0, 4_603_806_037_404_387_443),
            ("()D", 0, 4_601_071_866_289_660_972),
            ("B", 1, 0),
            ("()I", 0, 3_139_097_971),
            ("()I", 0, 431_529_176),
            ("()I", 0, 1_761_283_695),
            ("()I", 0, 1_749_940_626),
            ("()I", 0, 892_128_508),
            ("()J", 0, 668_424_937_071_768_037),
            ("()J", 0, 12_153_955_203_485_194_709),
            ("()J", 0, 13_110_832_183_001_539_954),
            ("()J", 0, 2_817_485_429_189_991_354),
            ("()J", 0, 2_943_695_534_161_593_524),
            ("(I)I", 100_000, 61_234),
            ("(I)I", 2, 1),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()F", 0, 1_042_491_880),
            ("()F", 0, 1_050_054_308),
            ("()F", 0, 1_052_569_062),
            ("()F", 0, 1_057_073_385),
            ("()F", 0, 1_063_079_282),
            ("()D", 0, 4_593_020_730_014_382_832),
            ("()D", 0, 4_605_115_589_750_076_780),
            ("()D", 0, 4_604_119_004_659_228_803),
            ("()D", 0, 4_594_815_422_194_230_172),
            ("()D", 0, 4_600_484_702_279_420_576),
            ("B", -1, 0),
            ("()I", 0, 1_155_099_827),
            ("()I", 0, 1_887_904_451),
            ("()I", 0, 52_699_159),
            ("()I", 0, 2_353_790_878),
            ("()I", 0, 2_843_631_209),
            ("()J", 0, 11_082_720_194_909_156_250),
            ("()J", 0, 7_365_572_370_171_403_210),
            ("()J", 0, 1_042_927_417_093_027_072),
            ("()J", 0, 5_714_200_691_875_627_035),
            ("()J", 0, 1_284_368_708_471_768_012),
            ("(I)I", 100_000, 72_250),
            ("(I)I", 2, 1),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 1),
            ("()F", 0, 1_055_429_502),
            ("()F", 0, 1_059_006_607),
            ("()F", 0, 1_051_444_686),
            ("()F", 0, 1_047_410_736),
            ("()F", 0, 993_998_336),
            ("()D", 0, 4_595_510_410_925_829_152),
            ("()D", 0, 4_605_483_158_569_067_175),
            ("()D", 0, 4_597_768_927_506_874_424),
            ("()D", 0, 4_592_467_298_951_052_168),
            ("()D", 0, 4_603_546_148_942_026_413),
            ("B", 42, 0),
            ("()I", 0, 3_124_862_261),
            ("()I", 0, 234_785_527),
            ("()I", 0, 2_934_422_497),
            ("()I", 0, 205_897_768),
            ("()I", 0, 1_325_939_940),
            ("()J", 0, 17_378_189_519_126_175_107),
            ("()J", 0, 13_054_956_121_601_698_494),
            ("()J", 0, 1_684_641_590_762_760_125),
            ("()J", 0, 8_324_226_458_996_739_737),
            ("()J", 0, 7_040_072_382_879_853_816),
            ("(I)I", 100_000, 78_032),
            ("(I)I", 2, 0),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()F", 0, 1_054_944_624),
            ("()F", 0, 1_061_157_337),
            ("()F", 0, 1_064_189_400),
            ("()F", 0, 1_053_158_422),
            ("()F", 0, 1_061_969_027),
            ("()D", 0, 4_595_558_753_466_665_200),
            ("()D", 0, 4_603_528_647_619_697_354),
            ("()D", 0, 4_596_725_693_450_382_048),
            ("()D", 0, 4_605_614_858_730_985_891),
            ("()D", 0, 4_595_372_825_410_515_644),
            ("B", 123, 0),
            ("()I", 0, 3_106_009_565),
            ("()I", 0, 1_018_954_901),
            ("()I", 0, 4_255_878_353),
            ("()I", 0, 1_295_249_578),
            ("()I", 0, 1_087_885_590),
            ("()J", 0, 10_590_819_468_225_173_317),
            ("()J", 0, 4_775_521_195_821_725_379),
            ("()J", 0, 11_480_691_991_081_848_159),
            ("()J", 0, 10_132_770_389_207_479_440),
            ("()J", 0, 2_992_351_518_418_085_755),
            ("(I)I", 100_000, 81_749),
            ("(I)I", 2, 1),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()F", 0, 1_046_336_276),
            ("()F", 0, 1_064_937_474),
            ("()F", 0, 1_055_561_810),
            ("()F", 0, 1_032_214_320),
            ("()F", 0, 1_035_359_040),
            ("()D", 0, 4_589_673_712_018_718_232),
            ("()D", 0, 4_591_203_812_603_306_104),
            ("()D", 0, 4_601_318_132_712_833_034),
            ("()D", 0, 4_606_051_033_908_269_006),
            ("()D", 0, 4_603_355_294_641_412_806),
            ("B", -9_223_372_036_854_775_808, 0),
            ("()I", 0, 3_139_482_720),
            ("()I", 0, 3_571_011_896),
            ("()I", 0, 1_033_096_058),
            ("()I", 0, 2_604_232_894),
            ("()I", 0, 2_737_687_030),
            ("()J", 0, 5_700_976_833_288_827_063),
            ("()J", 0, 2_158_390_814_503_909_950),
            ("()J", 0, 14_416_769_445_190_815_019),
            ("()J", 0, 4_662_897_195_779_605_027),
            ("()J", 0, 11_308_513_706_207_253_295),
            ("(I)I", 100_000, 88_844),
            ("(I)I", 2, 1),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()Z", 0, 0),
            ("()F", 0, 1_052_534_608),
            ("()F", 0, 1_041_637_052),
            ("()F", 0, 1_060_406_869),
            ("()F", 0, 1_019_108_832),
            ("()F", 0, 984_989_696),
            ("()D", 0, 4_603_099_813_478_851_706),
            ("()D", 0, 4_606_862_544_877_972_419),
            ("()D", 0, 4_592_193_768_113_781_944),
            ("()D", 0, 4_603_806_037_404_387_443),
            ("()D", 0, 4_601_071_866_289_660_972),
            ("B", 9_223_372_036_854_775_807, 0),
            ("()I", 0, 1_155_099_827),
            ("()I", 0, 1_887_904_451),
            ("()I", 0, 52_699_159),
            ("()I", 0, 2_353_790_878),
            ("()I", 0, 2_843_631_209),
            ("()J", 0, 11_082_720_194_909_156_250),
            ("()J", 0, 7_365_572_370_171_403_210),
            ("()J", 0, 1_042_927_417_093_027_072),
            ("()J", 0, 5_714_200_691_875_627_035),
            ("()J", 0, 1_284_368_708_471_768_012),
            ("(I)I", 100_000, 72_250),
            ("(I)I", 2, 1),
            ("(I)I", 1, 0),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 1),
            ("()Z", 0, 0),
            ("()Z", 0, 1),
            ("()F", 0, 1_055_429_502),
            ("()F", 0, 1_059_006_607),
            ("()F", 0, 1_051_444_686),
            ("()F", 0, 1_047_410_736),
            ("()F", 0, 993_998_336),
            ("()D", 0, 4_595_510_410_925_829_152),
            ("()D", 0, 4_605_483_158_569_067_175),
            ("()D", 0, 4_597_768_927_506_874_424),
            ("()D", 0, 4_592_467_298_951_052_168),
            ("()D", 0, 4_603_546_148_942_026_413),
            ("B", 7, 0),
            ("E", -1, 0),
            ("()I", 0, 3_138_328_473),
            ("B", 7, 0),
            ("E", 0, 0),
            ("()I", 0, 3_138_328_473),
            ("B", 7, 0),
            ("(I)I", 1, 0),
            ("()I", 0, 2_742_498_328),
            ("B", 7, 0),
            ("(I)I", 2, 1),
            ("()I", 0, 2_742_498_328),
            ("B", 7, 0),
            ("(I)I", 3, 1),
            ("()I", 0, 2_742_498_328),
            ("B", 7, 0),
            ("(I)I", 16, 11),
            ("()I", 0, 2_742_498_328),
            ("B", 7, 0),
            ("(I)I", 100_000, 64_236),
            ("()I", 0, 2_742_498_328),
            ("B", 7, 0),
            ("(I)I", 1_073_741_825, 20_678_044),
            ("()I", 0, 1_495_978_761),
            ("B", 7, 0),
            ("(I)I", 2_147_483_647, 1_569_164_236),
            ("()I", 0, 2_742_498_328),
            ("B", 7, 0),
            ("(I)I", 1_073_741_825, 20_678_044),
            ("(I)I", 1_073_741_825, 747_989_380),
            ("(I)I", 1_073_741_825, 1_053_566_254),
            ("(I)I", 1_073_741_825, 755_731_200),
            ("(I)I", 1_073_741_825, 259_278_708),
            ("(I)I", 1_073_741_825, 542_588_911),
            ("(I)I", 1_073_741_825, 178_712_961),
            ("(I)I", 1_073_741_825, 234_738_279),
            ("(I)I", 1_073_741_825, 249_143_924),
            ("(I)I", 1_073_741_825, 1_015_705_239),
            ("(I)I", 1_073_741_825, 546_366_576),
            ("(I)I", 1_073_741_825, 821_700_123),
            ("(I)I", 1_073_741_825, 472_334_535),
            ("(I)I", 1_073_741_825, 672_191_818),
            ("(I)I", 1_073_741_825, 222_046_325),
            ("(I)I", 1_073_741_825, 947_507_673),
            ("(I)I", 1_073_741_825, 599_578_047),
            ("(I)I", 1_073_741_825, 221_408_512),
            ("(I)I", 1_073_741_825, 192_020_652),
            ("(I)I", 1_073_741_825, 1_405_245),
            ("(I)I", 1_073_741_825, 841_354_194),
            ("(I)I", 1_073_741_825, 995_189_208),
            ("(I)I", 1_073_741_825, 963_395_226),
            ("(I)I", 1_073_741_825, 966_857_157),
            ("(I)I", 1_073_741_825, 234_949_896),
            ("(I)I", 1_073_741_825, 422_386_820),
            ("(I)I", 1_073_741_825, 98_840_652),
            ("(I)I", 1_073_741_825, 24_949_720),
            ("(I)I", 1_073_741_825, 84_695_114),
            ("(I)I", 1_073_741_825, 695_894_221),
            ("(I)I", 1_073_741_825, 762_112_598),
            ("(I)I", 1_073_741_825, 757_904_176),
            ("(I)I", 1_073_741_825, 774_385_494),
            ("(I)I", 1_073_741_825, 1_062_250_786),
            ("(I)I", 1_073_741_825, 954_693_997),
            ("(I)I", 1_073_741_825, 154_324_256),
            ("(I)I", 1_073_741_825, 410_513_601),
            ("(I)I", 1_073_741_825, 734_432_825),
            ("(I)I", 1_073_741_825, 550_929_406),
            ("(I)I", 1_073_741_825, 730_509_787),
            ("(I)I", 1_073_741_825, 313_737_537),
            ("(I)I", 1_073_741_825, 548_111_381),
            ("(I)I", 1_073_741_825, 881_203_740),
            ("(I)I", 1_073_741_825, 418_410_745),
            ("(I)I", 1_073_741_825, 892_468_855),
            ("(I)I", 1_073_741_825, 236_575_795),
            ("(I)I", 1_073_741_825, 721_885_387),
            ("(I)I", 1_073_741_825, 646_746_215),
            ("(I)I", 1_073_741_825, 702_912_363),
            ("(I)I", 1_073_741_825, 621_397_792),
            ("(I)I", 1_073_741_825, 685_325_857),
            ("(I)I", 1_073_741_825, 837_832_985),
            ("(I)I", 1_073_741_825, 287_270_123),
            ("(I)I", 1_073_741_825, 134_262_405),
            ("(I)I", 1_073_741_825, 777_850_131),
            ("(I)I", 1_073_741_825, 62_830_539),
            ("(I)I", 1_073_741_825, 1_021_533_657),
            ("(I)I", 1_073_741_825, 597_973_248),
            ("(I)I", 1_073_741_825, 935_978_156),
            ("(I)I", 1_073_741_825, 988_906_976),
            ("(I)I", 1_073_741_825, 902_271_148),
            ("(I)I", 1_073_741_825, 921_339_461),
            ("(I)I", 1_073_741_825, 964_672_590),
            ("(I)I", 1_073_741_825, 839_253_181),
            ("()I", 0, 1_414_244_528),
            ("R", 123, 0),
            ("()I", 0, 3_106_009_565),
            ("()I", 0, 1_018_954_901),
            ("()I", 0, 4_255_878_353),
            ("B", 123, 0),
            ("()I", 0, 3_106_009_565),
            ("()I", 0, 1_018_954_901),
            ("()I", 0, 4_255_878_353),
        ];
        for &(desc, arg, expected) in transcript {
            match desc {
                "B" => id = e.new_java_random(Some(arg)).unwrap(),
                "R" => {
                    id = e.new_java_random(Some(1)).unwrap();
                    e.java_random_next_int(id).unwrap();
                    invoke(
                        &mut e,
                        id,
                        "(J)V",
                        &[Register::Word(arg as u32), Register::Word(0)],
                    )
                    .unwrap();
                }
                "E" => assert!(
                    matches!(invoke(&mut e,id,"(I)I",&[Register::Word(arg as u32)]),Err(Error::UncaughtJavaException{object}) if e.java_instances.values[&object].class=="java/lang/IllegalArgumentException")
                ),
                _ => {
                    let args = if desc == "(I)I" {
                        vec![Register::Word(arg as u32)]
                    } else {
                        vec![]
                    };
                    let expected = if desc == "()J" || desc == "()D" {
                        Returned::Wide(expected)
                    } else {
                        Returned::Word(u32::try_from(expected).unwrap())
                    };
                    assert_eq!(
                        invoke(&mut e, id, desc, &args).unwrap(),
                        expected,
                        "{desc}, argument {arg}"
                    );
                }
            }
        }
        let bytes_vectors: &[(&[u8], i32)] = &[
            (&[], -1_192_035_722),
            (&[118], 1_672_896_916),
            (&[118, 250, 242], 1_672_896_916),
            (&[118, 250, 242, 184], 1_672_896_916),
            (&[118, 250, 242, 184, 148], 1_491_444_859),
            (&[118, 250, 242, 184, 148, 97, 182], 1_491_444_859),
            (&[118, 250, 242, 184, 148, 97, 182, 99], 1_491_444_859),
            (&[118, 250, 242, 184, 148, 97, 182, 99, 123], -1_244_121_273),
        ];
        for &(expected, after) in bytes_vectors {
            let id = e.new_java_random(Some(99)).unwrap();
            let array = e.new_byte_array(&vec![0; expected.len()]).unwrap();
            invoke(&mut e, id, "([B)V", &[Register::Reference(array)]).unwrap();
            assert_eq!(
                crate::java::arrays::primitive_bytes(&e, array).unwrap(),
                expected
            );
            assert_eq!(e.java_random_next_int(id).unwrap(), after);
        }
    }
}
