//! Android 16 Binder.java:276–277,716–747,1321–1322. The two stateless
//! source lambdas have VM-private names and no callable methods here.
mod blocking;
pub(in crate::java) mod identity;
mod methods;
use super::class_value::store;
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
pub(in crate::java) use methods::{declared, invoke, resolved, INTERFACE};

pub(in crate::java) fn definitions(
    owner: &str,
) -> impl Iterator<Item = droidvm_apk::dex::Method> + '_ {
    methods::definitions(owner).chain(identity::definitions(owner))
}

pub(in crate::java) fn clear_calling_identity(e: &mut Engine) -> Result<u64, Error> {
    crate::java::classes::initialize_engine(e, OWNER, e.current_tid)?;
    identity::clear(e)
}

pub(in crate::java) const OWNER: &str = "android/os/Binder";
#[cfg(test)]
const SUPPLIED: &str = "java/lang/ThreadLocal$SuppliedThreadLocal";
const PROVIDER: &str = "Lcom/android/internal/os/BinderInternal$WorkSourceProvider;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let supplier = construct(e, &["android/os/Binder$$VmWarnSupplier"], |_, _, _| Ok(()))?;
    let local = crate::java::thread_local::with_initial(e, supplier)?;
    store(
        e,
        OWNER,
        "sWarnOnBlockingOnCurrentThread",
        "Ljava/lang/ThreadLocal;",
        Operand::Reference(local),
    )?;
    let provider = construct(e, &["android/os/Binder$$VmWorkSource"], |_, _, _| Ok(()))?;
    store(
        e,
        OWNER,
        "sWorkSourceProvider",
        PROVIDER,
        Operand::Reference(provider),
    )
}

pub(super) fn init_holder(e: &mut Engine, id: u64, descriptor: u64) -> Result<u64, Error> {
    let token = e.allocate_local_binder_holder(id)?;
    let result = assign(e, id, OWNER, "mObject", "J", Value::Long(token as i64)).and_then(|()| {
        assign(
            e,
            id,
            OWNER,
            "mDescriptor",
            "Ljava/lang/String;",
            Value::Reference(descriptor),
        )
    });
    if let Err(err) = result {
        e.release_local_binder_holder(id, token)?;
        return Err(err);
    }
    Ok(token)
}

// Binder.java:753–756. Both local stubs attach themselves as the owner.
pub(super) fn attach_local(e: &mut Engine, id: u64, descriptor: &str) -> Result<(), Error> {
    let name = e.intern_utf16_string(&descriptor.encode_utf16().collect::<Vec<_>>())?;
    attach(e, id, id, name)
}

fn attach(e: &mut Engine, id: u64, owner: u64, name: u64) -> Result<(), Error> {
    assign(
        e,
        id,
        OWNER,
        "mOwner",
        "Landroid/os/IInterface;",
        Value::Reference(owner),
    )?;
    assign(
        e,
        id,
        OWNER,
        "mDescriptor",
        "Ljava/lang/String;",
        Value::Reference(name),
    )
}

impl Engine {
    /// Construct an unexported local Binder with a nullable descriptor.
    /// Its holder is a checked VM identifier, never a host pointer.
    pub fn new_local_binder(&mut self, descriptor: u64) -> Result<u64, Error> {
        self.construct_local_binder(None, descriptor)
    }

    pub(in crate::java) fn construct_local_binder(
        &mut self,
        receiver: Option<u64>,
        descriptor: u64,
    ) -> Result<u64, Error> {
        if descriptor != 0 && !crate::strings::is_string(self, descriptor) {
            return Err(Error::InvalidJavaObject("invalid Binder descriptor".into()));
        }
        crate::java::constructors::class_value::construct_on(
            self,
            &[OWNER],
            receiver,
            |e, id, _| init_holder(e, id, descriptor).map(|_| ()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::classes::{self, State};
    #[test]
    fn local_binder_initializes_the_registry_only_on_construction() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(
            e.java_methods.classes["android/os/IBinder"].state,
            State::Initialized
        );
        assert_eq!(
            e.java_methods.classes["android/os/Binder$NoImagePreloadHolder"].state,
            State::Uninitialized
        );
        let statics = &e.java_methods.classes[OWNER].fields;
        let Value::Reference(local) = statics[&(
            "sWarnOnBlockingOnCurrentThread".into(),
            "Ljava/lang/ThreadLocal;".into(),
        )] else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&local].class, SUPPLIED);
        assert_ne!(
            statics[&("sWorkSourceProvider".into(), PROVIDER.into())],
            Value::Reference(0)
        );
        let descriptor = e.new_string("example.service").unwrap();
        for name in [descriptor, 0] {
            let binder = e.new_local_binder(name).unwrap();
            assert!(e.new_local_binder(binder).is_err());
            let fields = &e.java_instances.values[&binder].fields;
            assert_eq!(
                fields[&(
                    OWNER.into(),
                    "mDescriptor".into(),
                    "Ljava/lang/String;".into()
                )],
                Value::Reference(name)
            );
            let Value::Long(token) = fields[&(OWNER.into(), "mObject".into(), "J".into())] else {
                panic!()
            };
            assert_eq!(e.registered_native_bytes(), 500);
            e.release_local_binder_holder(binder, token as u64).unwrap();
            assert_eq!(e.registered_native_bytes(), 0);
        }
    }
}
