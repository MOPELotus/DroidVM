//! Android 16 Parcelling.java:58–97 and ApplicationInfo.java:73–75,2232–2243.
//! Bootstrap no-argument helper classes have only an Object parent.
use super::{array_map, class_value::store};
use crate::java::{classes, constructors::class_value::construct, fields::Operand, values::Value};
use crate::{Engine, Error};

const CACHE: &str = "com/android/internal/util/Parcelling$Cache";
const TYPE: &str = "Landroid/util/ArrayMap;";
const INFO: &str = "android/content/pm/ApplicationInfo";
#[cfg(test)]
const CREATOR: &str = "android/content/pm/ApplicationInfo$1";
const PARCEL: &str = "Landroid/os/Parcelable$Creator;";

pub(super) fn cache(e: &mut Engine) -> Result<(), Error> {
    let id = array_map::create(e, 0)?;
    store(e, CACHE, "sCache", TYPE, Operand::Reference(id))
}

fn helper(e: &mut Engine, owner: &str) -> Result<u64, Error> {
    let key = e.intern_class(owner)?;
    classes::initialize_engine(e, CACHE, e.current_tid)?;
    let Value::Reference(map) =
        e.java_methods.classes[CACHE].fields[&("sCache".into(), TYPE.into())]
    else {
        return Err(Error::InvalidJavaObject("missing parcelling cache".into()));
    };
    array_map::get_or_insert(e, map, key, |vm| construct(vm, &[owner], |_, _, _| Ok(())))
}

pub(super) fn application_info(e: &mut Engine) -> Result<(), Error> {
    for kind in ["ForBoolean", "ForStringSet"] {
        let owner = format!("com/android/internal/util/Parcelling$BuiltIn${kind}");
        let id = helper(e, &owner)?;
        store(
            e,
            INFO,
            &format!("s{kind}"),
            &format!("L{owner};"),
            Operand::Reference(id),
        )?;
    }
    creator(e, INFO)
}

pub(super) fn creator(e: &mut Engine, owner: &str) -> Result<(), Error> {
    let index = if owner == "android/content/res/CompatibilityInfo" {
        2
    } else {
        1
    };
    let class = format!("{owner}${index}");
    let creator = construct(e, &[&class], |_, _, _| Ok(()))?;
    store(e, owner, "CREATOR", PARCEL, Operand::Reference(creator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, instances::Construction};
    #[test]
    fn parcel_helpers_share_a_sorted_map_even_with_colliding_hashes() {
        for hashes in [[7, 7], [20, 10], [10, 20]] {
            let mut e = Engine::new().unwrap();
            crate::jni::start_main(&mut e).unwrap();
            let owners = ["ForBoolean", "ForStringSet"]
                .map(|kind| format!("com/android/internal/util/Parcelling$BuiltIn${kind}"));
            let keys = owners
                .each_ref()
                .map(|owner| e.intern_class(owner).unwrap());
            e.java_methods
                .identity_hashes
                .extend(keys.into_iter().zip(hashes));
            classes::initialize_engine(&mut e, INFO, 1).unwrap();
            let Value::Reference(map) =
                e.java_methods.classes[CACHE].fields[&("sCache".into(), TYPE.into())]
            else {
                panic!()
            };
            let fields = &e.java_instances.values[&map].fields;
            let field = |name: &str, ty: &str| {
                fields[&("android/util/ArrayMap".into(), name.into(), ty.into())].clone()
            };
            assert_eq!(field("mSize", "I"), Value::Int(2));
            let Value::Reference(entries) = field("mArray", "[Ljava/lang/Object;") else {
                panic!()
            };
            for (index, owner) in owners.iter().enumerate() {
                let slot = if hashes[1] < hashes[0] {
                    1 - index
                } else {
                    index
                } as i32;
                assert_eq!(
                    arrays::get_reference(&e, entries, 2 * slot).unwrap(),
                    keys[index]
                );
                let id = arrays::get_reference(&e, entries, 2 * slot + 1).unwrap();
                assert_eq!(helper(&mut e, owner).unwrap(), id);
                assert_eq!(e.java_instances.values[&id].class, *owner);
                let name = if index == 0 {
                    "sForBoolean"
                } else {
                    "sForStringSet"
                };
                assert_eq!(
                    e.java_methods.classes[INFO].fields[&(name.into(), format!("L{owner};"))],
                    Value::Reference(id)
                );
            }
            let Value::Reference(creator) =
                e.java_methods.classes[INFO].fields[&("CREATOR".into(), PARCEL.into())]
            else {
                panic!()
            };
            assert_eq!(e.java_instances.values[&creator].class, CREATOR);
            assert_eq!(
                e.java_instances.values[&creator].construction,
                Construction::Complete
            );
            // A replaced value cannot be mistaken for the expected singleton.
            arrays::put_reference(&mut e, entries, 1, creator).unwrap();
            let first = usize::from(hashes[1] < hashes[0]);
            assert!(helper(&mut e, &owners[first]).is_err());
        }
    }
}
