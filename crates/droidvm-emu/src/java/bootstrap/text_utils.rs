//! Android 16 TextUtils.java lines 858, 2617 and 2619.
use crate::java::{
    constructors,
    fields::{self, Operand},
    instances,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/text/TextUtils";
const CREATOR: &str = "android/text/TextUtils$1";
const TYPE: &str = "Landroid/os/Parcelable$Creator;";
const OBJ: &str = "Ljava/lang/Object;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let creator = instances::allocate(e, OWNER, &format!("L{CREATOR};"))?;
    constructors::bootstrap(e, creator, CREATOR, &[])?;
    publish(e, "CHAR_SEQUENCE_CREATOR", TYPE, creator)?;
    let lock = instances::allocate(e, OWNER, OBJ)?;
    let target = MemberReference {
        owner: OBJ.into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    if !constructors::invoke(e, &target, lock)? {
        return Err(Error::JavaLinkingUnavailable(
            "TextUtils Object constructor".into(),
        ));
    }
    publish(e, "sLock", OBJ, lock)?;
    publish(e, "sTemp", "[C", 0)
}
fn publish(e: &mut Engine, name: &str, descriptor: &str, id: u64) -> Result<(), Error> {
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    fields::write(e, OWNER, "<clinit>", &field, 2, Operand::Reference(id))
}

pub(in crate::java) fn definition(owner: &str) -> Option<droidvm_apk::dex::Method> {
    (owner == OWNER).then(|| droidvm_apk::dex::Method {
        name: "isEmpty".into(),
        descriptor: "(Ljava/lang/CharSequence;)Z".into(),
        access_flags: 9,
        code: None,
    })
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    let Some(expected) = definition(owner) else {
        return Ok(false);
    };
    if name != expected.name || descriptor != expected.descriptor {
        return Ok(false);
    }
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    if class.source.is_some()
        || class.definition.name != "Landroid/text/TextUtils;"
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(super::shapes::Initializer::TextUtils)
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == descriptor && m.access_flags == 9 && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected TextUtils declaration".into(),
        ));
    }
    Ok(true)
}

// Android 16 InputFilter.java:31–52 and Spanned.java:26–27,171–199.
// Both interfaces have only abstract methods. Spanned.getSpans erases T to Object.
pub(in crate::java) fn interface_methods(
    class: &str,
) -> impl Iterator<Item = droidvm_apk::dex::Method> {
    let methods: &'static [(&str, &str)] = match class {
        "android/text/InputFilter" => &[(
            "filter",
            "(Ljava/lang/CharSequence;IILandroid/text/Spanned;II)Ljava/lang/CharSequence;",
        )],
        "android/text/Spanned" => &[
            ("getSpans", "(IILjava/lang/Class;)[Ljava/lang/Object;"),
            ("getSpanStart", "(Ljava/lang/Object;)I"),
            ("getSpanEnd", "(Ljava/lang/Object;)I"),
            ("getSpanFlags", "(Ljava/lang/Object;)I"),
            ("nextSpanTransition", "(IILjava/lang/Class;)I"),
        ],
        _ => &[],
    };
    methods
        .iter()
        .map(|&(name, descriptor)| droidvm_apk::dex::Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 0x401,
            code: None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        classes::{self, State},
        instances::Construction,
        values::Value,
    };
    #[test]
    fn filter_metadata_does_not_initialize_span_types() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, "android/text/InputFilter", 1).unwrap();
        let filter = &e.java_methods.classes["android/text/InputFilter"];
        assert_eq!(filter.state, State::Initialized);
        assert!(filter.fields.is_empty());
        let method = &filter.definition.methods[0];
        assert_eq!(method.name, "filter");
        assert_eq!(
            method.descriptor,
            "(Ljava/lang/CharSequence;IILandroid/text/Spanned;II)Ljava/lang/CharSequence;"
        );
        assert_eq!(
            e.java_methods.classes["android/text/Spanned"].state,
            State::Uninitialized
        );
        classes::initialize_engine(&mut e, "android/text/Spanned", 1).unwrap();
        let span = &e.java_methods.classes["android/text/Spanned"];
        assert_eq!(span.definition.interfaces, ["Ljava/lang/CharSequence;"]);
        assert_eq!(span.fields.len(), 16);
        assert_eq!(
            span.fields[&("SPAN_USER".into(), "I".into())],
            Value::Int(-16_777_216)
        );
        assert_eq!(
            span.fields[&("SPAN_PRIORITY".into(), "I".into())],
            Value::Int(0x00ff_0000)
        );
    }

    #[test]
    fn text_constants_and_distinct_singletons_do_not_initialize_parcelable_creator() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let c = &e.java_methods.classes[OWNER];
        assert_eq!(c.fields.len(), 49);
        assert_eq!(
            c.fields[&("ELLIPSIS_FILLER".into(), "C".into())],
            Value::Char(0xfeff)
        );
        assert_eq!(
            c.fields[&("sTemp".into(), "[C".into())],
            Value::Reference(0)
        );
        for (name, ty, class) in [
            ("CHAR_SEQUENCE_CREATOR", TYPE, CREATOR),
            ("sLock", OBJ, "java/lang/Object"),
        ] {
            let Value::Reference(id) = c.fields[&(name.into(), ty.into())] else {
                panic!()
            };
            let v = &e.java_instances.values[&id];
            assert_eq!(v.class, class);
            assert_eq!(v.construction, Construction::Complete);
            assert!(v.constructed_owners.contains("java/lang/Object"));
        }
        assert_eq!(
            e.java_methods.classes["android/os/Parcelable$Creator"].state,
            State::Uninitialized
        );
        let cursor = e.objects.next;
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(cursor, e.objects.next);
    }
}
