//! Android 16 ActivityThread.java:429–430 and Collections.java:2916–2937.
//! `SynchronizedMap` is already declared in the class-loader profile.
use super::array_map;
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{Engine, Error};

const SYNC: &str = "java/util/Collections$SynchronizedMap";
const MAP: &str = "Ljava/util/Map;";
const OBJECT: &str = "Ljava/lang/Object;";

impl Engine {
    /// Create a mutable, empty `ArrayMap` wrapped by `Collections.synchronizedMap`.
    pub fn new_synchronized_array_map(&mut self) -> Result<u64, Error> {
        let backing = array_map::create(self, 0)?;
        let owner = "java/util/Collections";
        classes::initialize_engine(self, owner, self.current_tid)?;
        construct(self, &[SYNC], |e, wrapper, owner| {
            assign(e, wrapper, owner, "m", MAP, Value::Reference(backing))?;
            assign(
                e,
                wrapper,
                owner,
                "mutex",
                OBJECT,
                Value::Reference(wrapper),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::instances;

    #[test]
    fn synchronized_maps_use_independent_mutable_backings_and_self_monitors() {
        let mut e = Engine::new().unwrap();
        let first = e.new_synchronized_array_map().unwrap();
        let second = e.new_synchronized_array_map().unwrap();
        assert_ne!(first, second);
        let mut previous = 0;
        for id in [first, second] {
            let wrapper = &e.java_instances.values[&id];
            assert_eq!(wrapper.class, SYNC);
            assert_eq!(wrapper.construction, instances::Construction::Complete);
            let field =
                |name: &str, ty: &str| &wrapper.fields[&(SYNC.into(), name.into(), ty.into())];
            assert_eq!(field("mutex", OBJECT), &Value::Reference(id));
            let Value::Reference(backing) = *field("m", MAP) else {
                panic!()
            };
            assert_ne!(backing, previous);
            previous = backing;
            let map = &e.java_instances.values[&backing];
            let owner = "android/util/ArrayMap";
            assert_eq!(map.class, owner);
            assert_eq!(map.construction, instances::Construction::Complete);
            assert_eq!(
                map.fields[&(owner.into(), "mSize".into(), "I".into())],
                Value::Int(0)
            );
            assert_eq!(
                map.fields[&(owner.into(), "mHashes".into(), "[I".into())],
                e.java_methods.classes["libcore/util/EmptyArray"].fields
                    [&("INT".into(), "[I".into())]
            );
        }
    }
}
