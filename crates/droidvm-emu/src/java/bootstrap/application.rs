//! Android 16 Context.java:914 and View.java:949. `NO_ID` is inlined.
use crate::{
    java::fields::{self, Operand},
    Engine, Error,
};
use droidvm_apk::dex::MemberReference;

pub(super) fn initialize_context(e: &mut Engine, owner: &str) -> Result<(), Error> {
    fields::write(
        e,
        owner,
        "<clinit>",
        &MemberReference {
            owner: "Landroid/content/Context;".into(),
            name: "sLastAutofillId".into(),
            descriptor: "I".into(),
        },
        0,
        Operand::Word(u32::MAX),
    )
}

const FACTORY_TYPE: &str = "Landroid/app/AppComponentFactory;";

pub(super) fn initialize_factory(e: &mut Engine, owner: &str) -> Result<(), Error> {
    let id = crate::java::instances::allocate(e, owner, FACTORY_TYPE)?;
    crate::java::constructors::bootstrap(e, id, owner, &[])?;
    super::class_value::store(e, owner, "DEFAULT", FACTORY_TYPE, Operand::Reference(id))
}

const RECEIVER_TYPE: &str = "android/content/BroadcastReceiver";
const PACKAGE_TYPE: &str = "android/app/LoadedApk";

impl Engine {
    /// The Android build supplies this read-only aconfig flag. A missing
    /// value cannot be inferred from a different device or a host property.
    pub fn configure_debug_store_enabled(&mut self, enabled: bool) -> Result<(), Error> {
        if self.java_methods.debug_store_enabled.is_some()
            || [PACKAGE_TYPE, RECEIVER_TYPE].iter().any(|owner| {
                self.java_methods.classes[*owner].state
                    != crate::java::classes::State::Uninitialized
            })
        {
            return Err(Error::DeviceProfile(
                "debug store flag already bound or in use".into(),
            ));
        }
        self.java_methods.debug_store_enabled = Some(enabled);
        Ok(())
    }
}

// BroadcastReceiver.java:62–63 and LoadedApk.java:111–112 read the
// same build flag independently when their respective classes initialize.
pub(super) fn initialize_debug_store(e: &mut Engine, owner: &str) -> Result<(), Error> {
    let enabled = e
        .java_methods
        .debug_store_enabled
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    super::class_value::store(
        e,
        owner,
        "DEBUG_STORE_ENABLED",
        "Z",
        Operand::Word(u32::from(enabled)),
    )
}

// LoadedApk.java:111–112,173. Only class initialization, no package instance.
pub(super) fn initialize_package(e: &mut Engine) -> Result<(), Error> {
    initialize_debug_store(e, PACKAGE_TYPE)?;
    let map = super::array_map::create(e, 4)?;
    super::class_value::store(
        e,
        PACKAGE_TYPE,
        "sApplications",
        "Landroid/util/ArrayMap;",
        Operand::Reference(map),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        assignability,
        classes::{self, State},
        values::Value,
    };
    #[test]
    fn default_factory_is_constructed_once_before_application_initialization() {
        let mut e = Engine::new().unwrap();
        let name = "android/app/AppComponentFactory";
        let key = ("DEFAULT".into(), FACTORY_TYPE.into());
        classes::initialize_engine(&mut e, name, 1).unwrap();
        let Value::Reference(id) = e.java_methods.classes[name].fields[&key] else {
            panic!("missing default factory")
        };
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, name);
        assert_eq!(
            instance.construction,
            crate::java::instances::Construction::Complete
        );
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        classes::initialize_engine(&mut e, name, 1).unwrap();
        assert_eq!(
            e.java_methods.classes[name].fields[&key],
            Value::Reference(id)
        );
        assert_eq!(e.java_methods.classes[APP].state, State::Uninitialized);
    }
    #[test]
    fn application_context_resolves_package_field_without_publishing_a_package() {
        const CONTEXT: &str = "android/app/ContextImpl";
        const PACKAGE: &str = "android/app/LoadedApk";
        let mut e = Engine::new().unwrap();
        assert!(assignability::subtype(&mut e, CONTEXT, BASE).unwrap());
        assert!(
            !assignability::subtype(&mut e, CONTEXT, "android/content/ContextWrapper").unwrap()
        );
        classes::initialize_engine(&mut e, CONTEXT, 1).unwrap();
        let context = &e.java_methods.classes[CONTEXT];
        assert!(context.bootstrap_shape.as_ref().unwrap().declares_finalizer);
        assert_eq!(context.definition.access_flags, 0);
        assert_eq!(context.definition.fields.len(), 64);
        assert!(context
            .definition
            .fields
            .iter()
            .any(|f| f.name == "mPackageInfo"
                && f.descriptor == "Landroid/app/LoadedApk;"
                && f.access_flags == 16));
        assert_eq!(
            context.fields[&("STATE_NOT_FOUND".into(), "I".into())],
            Value::Int(3)
        );
        let package = &e.java_methods.classes[PACKAGE];
        assert_eq!(package.definition.access_flags, 17);
        assert_eq!(package.definition.fields.len(), 36);
        assert_eq!(package.state, State::Uninitialized);
        assert_eq!(
            package.fields[&("sApplications".into(), "Landroid/util/ArrayMap;".into())],
            Value::Reference(0)
        );
        assert!(matches!(
            classes::initialize_engine(&mut e, PACKAGE, 1),
            Err(Error::JavaClassInitializationUnavailable(_))
        ));
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|v| v.class == PACKAGE || v.class == CONTEXT));
    }

    #[test]
    fn package_item_starts_without_a_user_badge_and_app_info_is_parcelable() {
        const ITEM: &str = "android/content/pm/PackageItemInfo";
        const INFO: &str = "android/content/pm/ApplicationInfo";
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        assert!(assignability::subtype(&mut e, INFO, ITEM).unwrap());
        assert!(assignability::subtype(&mut e, INFO, "android/os/Parcelable").unwrap());
        assert!(!assignability::subtype(&mut e, ITEM, "android/os/Parcelable").unwrap());
        for (owner, count) in [(ITEM, 10), (INFO, 77)] {
            assert_eq!(
                e.java_methods.classes[owner]
                    .definition
                    .fields
                    .iter()
                    .filter(|f| f.access_flags & 8 == 0)
                    .count(),
                count
            );
        }
        let id = super::super::new_default(&mut e, ITEM, "Landroid/content/pm/PackageItemInfo;")
            .unwrap();
        let fields = &e.java_instances.values[&id].fields;
        assert_eq!(
            fields[&(ITEM.into(), "showUserIcon".into(), "I".into())],
            Value::Int(-10_000)
        );
        assert_eq!(
            fields[&(ITEM.into(), "isArchived".into(), "Z".into())],
            Value::Boolean(false)
        );
        assert_eq!(e.java_methods.classes[INFO].state, State::Uninitialized);
        assert!(matches!(
            classes::initialize_engine(&mut e, INFO, 1),
            Err(Error::JniContext(_))
        ));
    }

    const APP: &str = "android/app/Application";
    const BASE: &str = "android/content/Context";
    #[test]
    fn application_initializes_context_but_does_not_construct_a_process_instance() {
        let mut e = Engine::new().unwrap();
        let key = ("sLastAutofillId".into(), "I".into());
        assert_eq!(e.java_methods.classes[BASE].fields[&key], Value::Int(0));
        classes::initialize_engine(&mut e, APP, 1).unwrap();
        for name in [APP, "android/content/ContextWrapper", BASE] {
            assert_eq!(e.java_methods.classes[name].state, State::Initialized);
            assert!(assignability::subtype(&mut e, APP, name).unwrap());
        }
        assert_eq!(e.java_methods.classes[BASE].fields[&key], Value::Int(-1));
        for name in [
            "android/content/ComponentCallbacks",
            "android/content/ComponentCallbacks2",
        ] {
            assert!(assignability::subtype(&mut e, APP, name).unwrap());
            assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
        }
        assert!(!e.java_instances.values.values().any(|o| o.class == APP));
        assert!(!e.java_methods.classes.contains_key("android/view/View"));
    }
    #[test]
    fn missing_context_constants_do_not_fall_back_to_zero() {
        let mut e = Engine::new().unwrap();
        let field = MemberReference {
            owner: "Landroid/content/Context;".into(),
            name: "BIND_REDUCTION_FLAGS".into(),
            descriptor: "J".into(),
        };
        assert!(matches!(
            fields::read(&mut e, BASE, &field, 1),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(e.java_methods.classes[BASE].state, State::Uninitialized);
    }
}
