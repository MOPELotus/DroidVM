//! Android 16 sun.misc.Cleaner:57–115,157–170. Claim the Runnable
//! under the class monitor and release the monitor before dispatch.
use super::{class_value::store, finalizers::new_queue};
use crate::java::{
    assignability, classes,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    instances::Construction,
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const OWNER: &str = "sun/misc/Cleaner";
const TY: &str = "Lsun/misc/Cleaner;";
const RUN: &str = "Ljava/lang/Runnable;";
const REF: &str = "java/lang/ref/Reference";
const QUEUE: &str = "Ljava/lang/ref/ReferenceQueue;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let queue = new_queue(e)?;
    store(e, OWNER, "dummyQueue", QUEUE, Operand::Reference(queue))
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Cleaner list".into())
}

fn field(e: &Engine, id: u64, key: &str, ty: &str) -> Result<u64, Error> {
    let value = if id == 0 {
        e.java_methods.classes[OWNER]
            .fields
            .get(&(key.into(), ty.into()))
    } else {
        e.java_instances
            .values
            .get(&id)
            .filter(|o| o.class == OWNER && o.construction == Construction::Complete)
            .and_then(|o| o.fields.get(&(OWNER.into(), key.into(), ty.into())))
    };
    match value {
        Some(Value::Reference(v)) => Ok(*v),
        _ => Err(invalid()),
    }
}

fn head(e: &mut Engine, id: u64) -> Result<(), Error> {
    let target = MemberReference {
        owner: TY.into(),
        name: "first".into(),
        descriptor: TY.into(),
    };
    fields::write(e, OWNER, "update", &target, 2, Operand::Reference(id))
}

fn link(e: &mut Engine, id: u64, key: &str, value: u64) -> Result<(), Error> {
    assign(e, id, OWNER, key, TY, Value::Reference(value))
}

impl Engine {
    /// Create one local phantom reference. A null runnable yields null.
    pub fn new_managed_cleaner(&mut self, referent: u64, thunk: u64) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        if thunk == 0 {
            return Ok(0);
        }
        if !assignability::reference(self, thunk, RUN)?
            || !assignability::reference(self, referent, "Ljava/lang/Object;")?
        {
            return Err(invalid());
        }
        let queue = field(self, 0, "dummyQueue", QUEUE)?;
        let mirror = self.intern_class(OWNER)?;
        monitor::check_synchronized(self, mirror)?;
        let id = construct(
            self,
            &[REF, "java/lang/ref/PhantomReference", OWNER],
            |e, id, owner| {
                if owner == REF {
                    assign(
                        e,
                        id,
                        REF,
                        "referent",
                        "Ljava/lang/Object;",
                        Value::Reference(referent),
                    )?;
                    assign(e, id, REF, "queue", QUEUE, Value::Reference(queue))?;
                } else if owner == OWNER {
                    assign(e, id, OWNER, "thunk", RUN, Value::Reference(thunk))?;
                }
                Ok(())
            },
        )?;
        monitor::synchronized(self, mirror, |e| {
            let first = field(e, 0, "first", TY)?;
            if first != 0 {
                if field(e, first, "prev", TY)? != 0 {
                    return Err(invalid());
                }
                link(e, id, "next", first)?;
                link(e, first, "prev", id)?;
            }
            head(e, id)?;
            Ok(id)
        })
        .inspect_err(|_| {
            self.java_instances.discard_unpublished(id);
        })
    }

    /// Remove a cleaner and transfer its runnable to the caller exactly once.
    /// The caller owns dispatch. This does not invoke the runnable or run GC.
    pub fn claim_cleaner_runnable(&mut self, id: u64) -> Result<Option<u64>, Error> {
        if id == 0 {
            return Err(invalid());
        }
        let mirror = self.intern_class(OWNER)?;
        monitor::synchronized(self, mirror, |e| {
            let next = field(e, id, "next", TY)?;
            let prev = field(e, id, "prev", TY)?;
            if next == id && prev == id {
                return Ok(None);
            }
            let first = field(e, 0, "first", TY)?;
            let thunk = field(e, id, "thunk", RUN)?;
            if thunk == 0
                || first == 0
                || (first == id) != (prev == 0)
                || (next != 0 && field(e, next, "prev", TY)? != id)
                || (prev != 0 && field(e, prev, "next", TY)? != id)
                || next == id
                || prev == id
            {
                return Err(invalid());
            }
            if prev == 0 {
                head(e, next)?;
            } else {
                link(e, prev, "next", next)?;
            }
            if next != 0 {
                link(e, next, "prev", prev)?;
            }
            link(e, id, "next", id)?;
            link(e, id, "prev", id)?;
            Ok(Some(thunk))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleaner_claim_splices_links_before_dispatch_once() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let runnable = crate::java::thread_current::current(&e).unwrap();
        let object = e.new_string("referent").unwrap();
        assert_eq!(e.new_managed_cleaner(object, 0).unwrap(), 0);
        assert!(e.new_managed_cleaner(object, object).is_err());
        let [tail, middle, remaining, newest] =
            [(); 4].map(|()| e.new_managed_cleaner(object, runnable).unwrap());
        assert_eq!(field(&e, 0, "first", TY).unwrap(), newest);
        assert!(e.claim_cleaner_runnable(object).is_err());
        for node in [middle, newest, tail, remaining] {
            assert_eq!(e.claim_cleaner_runnable(node).unwrap(), Some(runnable));
            assert_eq!(e.claim_cleaner_runnable(node).unwrap(), None);
            for key in ["prev", "next"] {
                assert_eq!(field(&e, node, key, TY).unwrap(), node);
            }
        }
        assert_eq!(field(&e, 0, "first", TY).unwrap(), 0);
    }
}
