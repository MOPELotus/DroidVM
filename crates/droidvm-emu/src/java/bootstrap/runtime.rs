//! Android 16 `Runtime.java`, lines 67–104, 724–725 and 1105.
//! Source hashes and the default OS call path are in `runtime.json`.
use super::shapes::Initializer;
use crate::java::{
    classes::{self, State},
    constructors,
    fields::{self, Operand},
    instances::{self, Construction},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "java/lang/Runtime";
const TYPE: &str = "Ljava/lang/Runtime;";

fn singleton_field() -> MemberReference {
    MemberReference {
        owner: TYPE.into(),
        name: "currentRuntime".into(),
        descriptor: TYPE.into(),
    }
}

fn trusted(e: &Engine) -> bool {
    e.java_methods.classes.get(OWNER).is_some_and(|class| {
        class.source.is_none()
            && class.definition.name == TYPE
            && matches!(
                class
                    .bootstrap_shape
                    .as_ref()
                    .map(|shape| shape.initializer),
                Some(Initializer::Runtime)
            )
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    if !trusted(e) || e.java_methods.classes[OWNER].state != State::Initializing(e.current_tid) {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    let object = instances::allocate(e, OWNER, TYPE)?;
    let result = constructors::runtime(e, object).and_then(|()| {
        fields::write(
            e,
            OWNER,
            "<clinit>",
            &singleton_field(),
            2,
            Operand::Reference(object),
        )
    });
    if result.is_err() {
        e.java_instances.discard_unpublished(object);
    }
    result
}

pub(in crate::java) fn get(e: &mut Engine, owner: &str) -> Result<u64, Error> {
    if !trusted(e) {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    if !e.java_methods.classes.contains_key(owner) {
        return Err(Error::JavaLinkingUnavailable(
            "Runtime.getRuntime requires a known managed caller".into(),
        ));
    }
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    let Operand::Reference(object) = fields::read(e, OWNER, &singleton_field(), 2)? else {
        return Err(Error::InvalidJavaField(
            "invalid Runtime singleton field".into(),
        ));
    };
    if !e
        .java_instances
        .values
        .get(&object)
        .is_some_and(|instance| {
            instance.class == OWNER && instance.construction == Construction::Complete
        })
    {
        return Err(Error::InvalidJavaObject(
            "Runtime singleton is not constructed".into(),
        ));
    }
    Ok(object)
}

pub(super) fn available_processors(e: &mut Engine, owner: &str) -> Result<u32, Error> {
    get(e, owner)?;
    // Default BlockGuardOs forwards to Linux.sysconf. The Java native wrapper
    // clears errno before the call. Runtime asks for CONF, not ONLN.
    crate::clocks::set_errno(e, 0)?;
    e.properties.configured_processors()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::values::Value;
    use crate::{clocks, properties};
    use std::path::Path;

    const CALLER: &str = "java/lang/Object";
    const LIST: &str = "java/util/ArrayList";

    #[test]
    fn singleton_uses_a_constructed_resizable_list_and_default_fields() {
        let mut e = Engine::new().unwrap();
        assert!(initialize(&mut e).is_err());
        let object = get(&mut e, CALLER).unwrap();
        assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&("finalizeOnExit".into(), "Z".into())],
            Value::Boolean(false)
        );
        let instance = &e.java_instances.values[&object];
        assert!(instance.constructed_owners.contains(CALLER));
        assert!(instance.constructed_owners.contains(OWNER));
        let field =
            |name: &str, ty: &str| &instance.fields[&(OWNER.into(), name.into(), ty.into())];
        assert_eq!(field("shuttingDown", "Z"), &Value::Boolean(false));
        assert_eq!(
            field("mLibPaths", "[Ljava/lang/String;"),
            &Value::Reference(0)
        );
        let Value::Reference(hooks) = field("shutdownHooks", "Ljava/util/List;") else {
            panic!()
        };
        let list = &e.java_instances.values[hooks];
        assert_eq!(list.class, LIST);
        assert_eq!(list.construction, Construction::Complete);
        assert_eq!(
            list.fields[&(LIST.into(), "size".into(), "I".into())],
            Value::Int(0)
        );
        let array = "[Ljava/lang/Object;";
        let default = &e.java_methods.classes[LIST].fields
            [&("DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(), array.into())];
        assert_ne!(*default, Value::Reference(0));
        assert_eq!(
            &list.fields[&(LIST.into(), "elementData".into(), array.into())],
            default
        );
        assert_eq!(
            e.java_methods.classes["java/lang/Thread"].state,
            State::Uninitialized
        );
        let cursor = e.objects.next;
        assert_eq!(get(&mut e, CALLER).unwrap(), object);
        assert_eq!(e.objects.next, cursor);
        assert!(constructors::runtime(&mut e, object).is_err());
    }

    #[test]
    fn blocked_list_construction_leaves_singleton_unpublished() {
        let mut e = Engine::new().unwrap();
        e.java_methods.classes.get_mut(LIST).unwrap().state = State::Initializing(2);
        assert!(matches!(
            get(&mut e, CALLER),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|instance| instance.class == OWNER));
        let class = &e.java_methods.classes[OWNER];
        assert_eq!(class.state, State::Uninitialized);
        assert_eq!(
            class.fields[&("currentRuntime".into(), TYPE.into())],
            Value::Reference(0)
        );
        e.java_methods.classes.get_mut(LIST).unwrap().state = State::Uninitialized;
        assert_ne!(get(&mut e, CALLER).unwrap(), 0);
    }

    #[test]
    fn processor_query_requires_the_device_profile_and_a_complete_singleton() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(
            available_processors(&mut e, CALLER),
            Err(Error::DeviceProfile(_))
        ));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let profile = root.join("profiles/generic/profile.json");
        let metadata: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&profile).unwrap()).unwrap();
        e.properties = properties::Store::verified(
            &profile,
            &root.join("device/device.json"),
            metadata["apk_sha256"].as_str().unwrap(),
        )
        .unwrap()
        .0;
        clocks::set_errno(&mut e, 71).unwrap();
        assert_eq!(available_processors(&mut e, CALLER).unwrap(), 8);
        assert_eq!(e.read(clocks::errno_cell(&e).unwrap(), 4).unwrap(), [0; 4]);
        let object = get(&mut e, CALLER).unwrap();
        e.java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Allocated;
        assert!(matches!(
            available_processors(&mut e, CALLER),
            Err(Error::InvalidJavaObject(_))
        ));
    }
}
