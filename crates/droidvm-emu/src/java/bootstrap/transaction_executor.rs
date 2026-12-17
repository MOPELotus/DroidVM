//! Android 16 TransactionExecutor.java:51–63, PendingTransactionActions.java:42–58,
//! TransactionExecutorHelper.java:48–58 and IntArray.java:51–58.
use super::{class_value::store, unsafe_singleton};
use crate::java::{
    arrays, assignability,
    constructors::{assign, class_value::construct},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};

const EXECUTOR: &str = "android/app/servertransaction/TransactionExecutor";
const CLIENT_T: &str = "Landroid/app/ClientTransactionHandler;";
const PENDING: &str = "android/app/servertransaction/PendingTransactionActions";
const HELPER: &str = "android/app/servertransaction/TransactionExecutorHelper";
const ARRAY: &str = "android/util/IntArray";
const ARRAY_T: &str = "Landroid/util/IntArray;";
const STATES: &str = "ON_RESUME_PRE_EXCUTION_STATES";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    // getSimpleName() on this top-level class produces the suffix, not a literal.
    let tag = e.new_string(HELPER.rsplit('/').next().unwrap())?;
    store(
        e,
        HELPER,
        "TAG",
        "Ljava/lang/String;",
        Operand::Reference(tag),
    )?;
    // ActivityLifecycleItem.java:50,52. Keep the framework's field spelling.
    let states = arrays::allocate(e, HELPER, "[I", 2)?;
    for (index, state) in [(0, 2_i32), (1, 4)] {
        arrays::put_element(e, states, index, "[I", &state.to_le_bytes())?;
    }
    store(e, HELPER, STATES, "[I", Operand::Reference(states))
}

fn helper(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[HELPER], |e, id, owner| {
        let sequence = construct(e, &[ARRAY], |e, seq, ty| {
            // ArrayUtils.java:66–67 -> dalvik_system_VMRuntime.cc:145–153.
            // ART region_space-inl.h:34 and runtime_globals.h:122–123 align to
            // eight bytes. array-alloc-inl.h:94–99 exposes all usable int slots.
            let (base, width) = unsafe_singleton::layout(e, ARRAY, "[I")?;
            let bytes = (base + 6 * width).next_multiple_of(8);
            let capacity = (bytes - base) / width;
            let values = arrays::allocate(e, ty, "[I", capacity as i32)?;
            assign(e, seq, ty, "mValues", "[I", Value::Reference(values))?;
            assign(e, seq, ty, "mSize", "I", Value::Int(0))
        })?;
        assign(
            e,
            id,
            owner,
            "mLifecycleSequence",
            ARRAY_T,
            Value::Reference(sequence),
        )
    })
}

fn pending(e: &mut Engine) -> Result<u64, Error> {
    // clear() on a fresh instance leaves the four fields at their Java defaults.
    construct(e, &[PENDING], |_, _, _| Ok(()))
}

pub(super) fn create(e: &mut Engine, client: u64) -> Result<u64, Error> {
    if !e.java_instances.values.get(&client).is_some_and(|v| {
        v.construction == Construction::Complete
            || v.construction == Construction::Running(e.current_tid)
    }) || !assignability::reference(e, client, CLIENT_T)?
    {
        return Err(Error::InvalidJavaObject(
            "expected an active ClientTransactionHandler".into(),
        ));
    }
    construct(e, &[EXECUTOR], |e, id, owner| {
        let actions = pending(e)?;
        assign(
            e,
            id,
            owner,
            "mPendingActions",
            &format!("L{PENDING};"),
            Value::Reference(actions),
        )?;
        let helper = helper(e)?;
        assign(
            e,
            id,
            owner,
            "mHelper",
            &format!("L{HELPER};"),
            Value::Reference(helper),
        )?;
        assign(
            e,
            id,
            owner,
            "mTransactionHandler",
            CLIENT_T,
            Value::Reference(client),
        )
    })
}

impl Engine {
    /// Build an executor for a managed client without submitting a transaction.
    pub fn new_transaction_executor(&mut self, client: u64) -> Result<u64, Error> {
        create(self, client)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field<'a>(e: &'a Engine, id: u64, name: &str, ty: &str) -> &'a Value {
        let obj = &e.java_instances.values[&id];
        &obj.fields[&(obj.class.clone(), name.into(), ty.into())]
    }
    fn sequence(e: &Engine, id: u64) -> u64 {
        let Value::Reference(sequence) = field(e, id, "mLifecycleSequence", ARRAY_T) else {
            panic!()
        };
        assert_eq!(field(e, *sequence, "mSize", "I"), &Value::Int(0));
        let Value::Reference(values) = field(e, *sequence, "mValues", "[I") else {
            panic!()
        };
        assert_eq!(arrays::length(e, *values).unwrap(), 7);
        *values
    }
    #[test]
    fn helper_has_private_empty_storage_and_shared_resume_states() {
        let mut e = Engine::new().unwrap();
        let first = helper(&mut e).unwrap();
        let second = helper(&mut e).unwrap();
        assert_ne!(sequence(&e, first), sequence(&e, second));
        let fields = &e.java_methods.classes[HELPER].fields;
        let Value::Reference(states) = fields[&(STATES.into(), "[I".into())] else {
            panic!()
        };
        assert_eq!(
            arrays::primitive_bytes(&e, states).unwrap(),
            &[2, 0, 0, 0, 4, 0, 0, 0]
        );
        let Value::Reference(tag) = fields[&("TAG".into(), "Ljava/lang/String;".into())] else {
            panic!()
        };
        assert!(crate::strings::contents(&e, tag)
            .unwrap()
            .iter()
            .copied()
            .eq("TransactionExecutorHelper".encode_utf16()));
    }
    #[test]
    fn fresh_actions_are_clear_and_cannot_stand_in_for_a_client() {
        let mut e = Engine::new().unwrap();
        let actions = pending(&mut e).unwrap();
        for name in ["mRestoreInstanceState", "mCallOnPostCreate"] {
            assert_eq!(field(&e, actions, name, "Z"), &Value::Boolean(false));
        }
        assert_eq!(
            field(&e, actions, "mOldState", "Landroid/os/Bundle;"),
            &Value::Reference(0)
        );
        assert_eq!(
            field(&e, actions, "mStopInfo", &format!("L{PENDING}$StopInfo;")),
            &Value::Reference(0)
        );
        assert!(e.new_transaction_executor(0).is_err());
        assert!(e.new_transaction_executor(actions).is_err());
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|v| v.class == EXECUTOR));
    }
}
