//! Host publication does not trigger class loading or active initialization.
use super::{decode, invalid, store_slot, Value};
use crate::java::{assignability, classes::State, instances::Construction};
use crate::{jni, Engine, Error, NativeArgument};

const PUBLIC: u32 = 1;
const STATIC: u32 = 8;
const FINAL: u32 = 16;

impl Engine {
    /// Set a mutable public static field declared by an initialized public DEX class.
    /// Use an internal class name such as `example/Config` and an exact field descriptor.
    /// The host has no declaring-class or package privileges. Inherited fields must
    /// be addressed through their declaring class. References are VM identities,
    /// valid JNI handles, or zero for null.
    pub fn set_static_field(
        &mut self,
        class: &str,
        name: &str,
        descriptor: &str,
        value: NativeArgument,
    ) -> Result<(), Error> {
        if !jni::is_attached(self) || jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "static field write requires an attached thread without a pending exception".into(),
            ));
        }
        let owner = self
            .java_methods
            .classes
            .get(class)
            .ok_or_else(|| invalid("static field owner not loaded"))?;
        if owner.source.is_none()
            || owner.bootstrap_shape.is_some()
            || owner.definition.access_flags & PUBLIC == 0
        {
            return Err(invalid(
                "static field owner must be a public application class",
            ));
        }
        if owner.state != State::Initialized {
            return Err(invalid("static field owner not initialized"));
        }
        let field = owner
            .definition
            .fields
            .iter()
            .find(|field| field.name == name && field.descriptor == descriptor)
            .ok_or_else(|| {
                Error::InvalidJavaField(format!("no declared field {class}.{name}:{descriptor}"))
            })?;
        let flags = field.access_flags;
        // The host cannot act as a class initializer or a privileged caller.
        if !field.is_static || flags & (PUBLIC | STATIC | FINAL) != (PUBLIC | STATIC) {
            return Err(invalid("host write requires a mutable public static field"));
        }
        let next = host_value(self, descriptor, value)?;
        let slot = self
            .java_methods
            .classes
            .get_mut(class)
            .and_then(|c| c.fields.get_mut(&(name.into(), descriptor.into())))
            .ok_or_else(|| invalid("missing declared static field storage"))?;
        decode(descriptor, slot)?;
        store_slot(slot, flags, next);
        Ok(())
    }
}

fn host_value(e: &mut Engine, descriptor: &str, value: NativeArgument) -> Result<Value, Error> {
    let value = match value {
        NativeArgument::Boolean(v) => Value::Boolean(v),
        NativeArgument::Byte(v) => Value::Byte(v),
        NativeArgument::Char(v) => Value::Char(v),
        NativeArgument::Short(v) => Value::Short(v),
        NativeArgument::Int(v) => Value::Int(v),
        NativeArgument::Long(v) => Value::Long(v),
        NativeArgument::Float(v) => Value::FloatBits(v.to_bits()),
        NativeArgument::Double(v) => Value::DoubleBits(v.to_bits()),
        NativeArgument::Reference(handle) => {
            let id = jni::resolve_reference(e, handle)?;
            if e.strings.pending_construction.contains(&id)
                || e.java_instances
                    .values
                    .get(&id)
                    .is_some_and(|v| v.construction != Construction::Complete)
                || !assignability::reference(e, id, descriptor)?
            {
                return Err(invalid("incomplete or incompatible guest field reference"));
            }
            Value::Reference(id)
        }
    };
    decode(descriptor, &value)?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        classes,
        fields::tests::{field, install},
        source::Source,
    };
    use crate::RegisterARM64;
    use droidvm_apk::dex::InitialValue;
    use std::sync::Arc;

    const OWNER: &str = "test/Holder";
    const STRING: &str = "Ljava/lang/String;";

    fn fixture() -> Engine {
        let mut e = Engine::new().unwrap();
        crate::jni::install_jvm(&mut e).unwrap();
        crate::jni::install_env(&mut e).unwrap();
        install(
            &mut e,
            OWNER,
            "java/lang/Object",
            vec![
                field("mode", "I", 0x49, InitialValue::Int(1)),
                field("text", STRING, 9, InitialValue::Null),
                field("locked", "I", 25, InitialValue::Int(5)),
                field("private", "I", 10, InitialValue::Int(6)),
                field("member", "I", 1, InitialValue::Int(0)),
            ],
        );
        install(&mut e, "test/Child", OWNER, vec![]);
        let source = Arc::new(
            Source::from_bytes("test.dex".into(), crate::java::tests::minimal_dex()).unwrap(),
        );
        for class in [OWNER, "test/Child"] {
            e.java_methods.classes.get_mut(class).unwrap().source = Some(source.clone());
        }
        e
    }

    #[test]
    fn host_write_never_initializes_or_follows_an_inherited_declaration() {
        let mut e = fixture();
        let input = NativeArgument::Int(77);
        assert!(e.set_static_field(OWNER, "mode", "I", input).is_err());
        assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
        classes::initialize_engine(&mut e, "test/Child", 1).unwrap();
        e.set_static_field(OWNER, "mode", "I", input).unwrap();
        let old = e.java_methods.classes[OWNER].fields.clone();
        assert_eq!(old[&("mode".into(), "I".into())], Value::Int(77));
        for name in ["missing", "locked", "member", "private"] {
            assert!(e.set_static_field(OWNER, name, "I", input).is_err());
        }
        assert!(e
            .set_static_field("test/Child", "mode", "I", input)
            .is_err());
        assert!(e
            .set_static_field(OWNER, "mode", "F", NativeArgument::Float(1.0))
            .is_err());
        assert!(e
            .set_static_field(OWNER, "mode", "I", NativeArgument::Float(1.0))
            .is_err());
        assert_eq!(old, e.java_methods.classes[OWNER].fields);
    }

    #[test]
    fn host_write_resolves_handles_and_refuses_unassignable_values() {
        let mut e = fixture();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let id = e.new_string("test").unwrap();
        e.uc.reg_write(RegisterARM64::X1, id).unwrap();
        jni::call(&mut e, 21).unwrap(); // NewGlobalRef
        let handle = e.reg(0).unwrap();
        assert_ne!(handle, id);
        e.set_static_field(OWNER, "text", STRING, NativeArgument::Reference(handle))
            .unwrap();
        let bytes = e.new_byte_array(&[1]).unwrap();
        for invalid in [bytes, u64::MAX] {
            assert!(e
                .set_static_field(OWNER, "text", STRING, NativeArgument::Reference(invalid))
                .is_err());
        }
        let key = ("text".into(), STRING.into());
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&key],
            Value::Reference(id)
        );
        e.set_static_field(OWNER, "text", STRING, NativeArgument::Reference(0))
            .unwrap();
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&key],
            Value::Reference(0)
        );
    }
}
