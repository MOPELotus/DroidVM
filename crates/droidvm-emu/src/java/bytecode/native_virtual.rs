//! Virtual entry for selected bootstrap methods and ordinary DEX classes.
pub(super) mod context;
pub(super) mod explicit_intent;
mod handler_send;
mod on_create;
mod provider;
mod sqlite;
#[cfg(test)]
mod thread_start_tests;
use super::{Frame, Register};
use crate::java::linking::Dispatch;
use crate::{Engine, Error};
pub(super) const MAP: &str = "java/util/Map";
pub(super) const SEQUENCE: &str = "java/lang/CharSequence";

pub(super) fn interface_declared(
    e: &Engine,
    interface: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if (interface == MAP
        && !crate::java::bootstrap::hash_map::definitions(MAP)
            .any(|m| m.name == name && m.descriptor == descriptor))
        || (interface == SEQUENCE
            && !crate::java::native_methods::CHAR_SEQUENCE.contains(&(name, descriptor)))
    {
        return Ok(false);
    }
    if !e.java_methods.classes.get(interface).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == descriptor
                    && m.access_flags == 0x401
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(format!(
            "invalid {interface} declaration"
        )));
    }

    Ok(true)
}

pub(super) fn invoke_known_interface(
    e: &mut Engine,
    caller: &str,
    interface: &str,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    args: &[Register],
    pending: &mut Option<super::Returned>,
) -> Result<Option<Frame<'static>>, Error> {
    use crate::java::{constructors::throwable, linking, types};
    if receiver == 0 {
        let method = types::pretty_method(target)?;
        let msg =
            format!("Attempt to invoke interface method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &msg)?,
        });
    }
    // CharSequence.java:67 and String.java:797–811. String references
    // use the UTF-16 string store instead of java_instances. Builders
    // and user-defined implementations still require virtual lookup.
    let owner = if interface == SEQUENCE && crate::strings::is_string(e, receiver) {
        "java/lang/String".to_owned()
    } else {
        let (owner, index) =
            linking::virtual_method(e, caller, target, receiver, Dispatch::Interface)?;
        if e.java_methods.classes[&owner].source.is_some() {
            return resolved_frame(e, owner, index, args).map(Some);
        }
        owner
    };
    if interface != MAP && interface != SEQUENCE {
        *pending = Some(crate::java::preferences::invoke(
            e,
            receiver,
            &target.name,
            &args[1..],
        )?);
        return Ok(None);
    }
    let implementation = droidvm_apk::dex::MemberReference {
        owner: format!("L{owner};"),
        name: target.name.clone(),
        descriptor: target.descriptor.clone(),
    };
    let result =
        super::jni_virtual::invoke(e, &implementation, receiver, &args[1..])?.ok_or_else(|| {
            Error::JavaLinkingUnavailable(format!("unsupported {interface} implementation"))
        })?;
    *pending = Some(result);
    Ok(None)
}

pub(super) fn equals(
    engine: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    other: u64,
    dispatch: Dispatch,
    pending: &mut Option<super::Returned>,
) -> Result<Option<Frame<'static>>, Error> {
    use crate::java::{assignability, linking, object_equals};
    object_equals::declared(engine, "java/lang/Object", "equals", &target.descriptor)?;
    if receiver == 0 {
        let method = crate::java::types::pretty_method(target)?;
        let message =
            format!("Attempt to invoke virtual method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::null_with_message(engine, &message)?,
        });
    }
    assignability::reference(engine, other, "Ljava/lang/Object;")?;
    let dynamic = assignability::reference_descriptor(engine, receiver)?;
    // Object.java:205–206. Nonvirtual invocation selects the Object body directly.
    if matches!(dispatch, Dispatch::Nonvirtual(_)) {
        *pending = Some(super::Returned::Word(u32::from(receiver == other)));
        return Ok(None);
    }
    if dynamic == "Ljava/lang/String;" {
        let implementation = droidvm_apk::dex::MemberReference {
            owner: dynamic,
            name: target.name.clone(),
            descriptor: target.descriptor.clone(),
        };
        *pending = super::jni_virtual::invoke(
            engine,
            &implementation,
            receiver,
            &[Register::Reference(other)],
        )?;
        return Ok(None);
    }
    // Android 16 Object.java:205–206 and Class.java:191. Class is final
    // and inherits Object.equals. VM mirrors live outside instance storage.
    if dynamic.starts_with('[') || crate::java::types::is_mirror(engine, receiver) {
        *pending = Some(super::Returned::Word(u32::from(receiver == other)));
        return Ok(None);
    }
    let (owner, index) =
        linking::virtual_method(engine, caller, target, receiver, Dispatch::Virtual)?;
    object_equals::audit_chain(engine, &dynamic)?;
    if owner == "java/lang/Object" {
        *pending = Some(super::Returned::Word(u32::from(receiver == other)));
        return Ok(None);
    }
    if engine.java_methods.classes[&owner].source.is_none() {
        return Err(Error::JavaLinkingUnavailable(format!(
            "Object.equals receiver {dynamic}: unsupported bootstrap override {owner}"
        )));
    }
    resolved_frame(
        engine,
        owner,
        index,
        &[Register::Reference(receiver), Register::Reference(other)],
    )
    .map(Some)
}

impl<'a> Frame<'a> {
    fn object_equals(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
        target: &droidvm_apk::dex::MemberReference,
        receiver: u64,
        args: &[Register],
    ) -> Result<Option<Frame<'a>>, Error> {
        use crate::java::object_equals;
        if !matches!(instruction as u8, 0x6e | 0x74)
            || target.descriptor != object_equals::SIGNATURE
            || args.len() != 2
        {
            return Err(self.invalid("invalid Object.equals invocation"));
        }
        let other = match args[1] {
            Register::Reference(id) => id,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("equals argument is not a reference")),
        };
        equals(
            engine,
            &self.class,
            target,
            receiver,
            other,
            Dispatch::Virtual,
            &mut self.pending_result,
        )
    }

    fn invoke_interface(
        &mut self,
        e: &mut Engine,
        target: &droidvm_apk::dex::MemberReference,
        receiver: u64,
        args: &[Register],
    ) -> Result<Option<Frame<'a>>, Error> {
        if let Some(value) =
            crate::java::class_queries::annotations::invoke(e, receiver, target, args.len())?
        {
            self.pending_result = Some(super::Returned::Word(u32::from(value)));
            return Ok(None);
        }
        if target.name == "run" && target.descriptor == "()V" {
            return self.invoke_run(e, Dispatch::Interface, target, receiver);
        }
        if let Some(result) =
            crate::java::bootstrap::read_write_lock::interface(e, target, receiver, &args[1..])?
        {
            self.pending_result = Some(result);
            return Ok(None);
        }
        let interface = match target.owner.as_str() {
            "Ljava/lang/CharSequence;" => SEQUENCE,
            "Ljava/util/Map;" => MAP,
            _ => {
                if let Some(class) = crate::java::preferences::interface(target) {
                    class
                } else {
                    if let Some(result) = modeled_bootstrap_interface(
                        e,
                        &self.class,
                        target,
                        receiver,
                        &args[1..],
                    )? {
                        self.pending_result = Some(result);
                        return Ok(None);
                    }
                    return managed(e, &self.class, target, args, Dispatch::Interface).map(Some);
                }
            }
        };
        if !interface_declared(e, interface, &target.name, &target.descriptor)? {
            if let Some(result) =
                modeled_bootstrap_interface(e, &self.class, target, receiver, &args[1..])?
            {
                self.pending_result = Some(result);
                return Ok(None);
            }
            return managed(e, &self.class, target, args, Dispatch::Interface).map(Some);
        }
        invoke_known_interface(
            e,
            &self.class,
            interface,
            target,
            receiver,
            args,
            &mut self.pending_result,
        )
    }
    fn invoke_factory(
        &mut self,
        engine: &mut Engine,
        target: &droidvm_apk::dex::MemberReference,
        args: &[Register],
        dispatch: Dispatch,
    ) -> Result<Option<Frame<'a>>, Error> {
        use super::factory::{self, Invocation};
        if matches!(
            args.first(),
            Some(Register::Reference(0) | Register::Word(0))
        ) {
            check_null_virtual(engine, target)?;
        }
        match factory::dispatch(engine, &self.class, target, args, dispatch)? {
            Invocation::Managed(frame) => Ok(Some(frame)),
            Invocation::Framework(id) => {
                self.pending_result = Some(super::Returned::Reference(id));
                Ok(None)
            }
        }
    }

    pub(super) fn invoke_virtual(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
    ) -> Result<Option<Frame<'a>>, Error> {
        use crate::java::bootstrap::{binder, bundle, cursor::sqlite as cursor};
        let (target, registers) = self.invocation_target(instruction, false)?;
        let receiver = match self.get(registers[0])? {
            Register::Reference(reference) => reference,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("virtual receiver is not a reference")),
        };
        let args = registers
            .iter()
            .map(|&i| self.get(i))
            .collect::<Result<Vec<_>, _>>()?;
        if target.owner.starts_with('[') && target.name == "clone" {
            if !matches!(instruction as u8, 0x6e | 0x74)
                || target.descriptor != "()Ljava/lang/Object;"
                || args.len() != 1
            {
                return Err(self.invalid("invalid array clone invocation"));
            }
            let copy = crate::java::arrays::clone::invoke(engine, &self.class, &target, receiver)?;
            self.pending_result = Some(super::Returned::Reference(copy));
            return Ok(None);
        }
        let interface = matches!(instruction as u8, 0x72 | 0x78);
        if interface {
            if let Some(value) = crate::java::asset_tables::xml::invoke(
                engine,
                &self.class,
                &target,
                receiver,
                &args[1..],
            )? {
                self.pending_result = Some(value);
                return Ok(None);
            }
        }
        for invoke in [binder::invoke, bundle::invoke, cursor::invoke] {
            if let Some(value) = invoke(
                engine,
                &self.class,
                &target,
                receiver,
                &args[1..],
                instruction as u8,
            )? {
                self.pending_result = Some(value);
                return Ok(None);
            }
        }
        if !interface {
            if let Some(value) = crate::java::bootstrap::streams::input::invoke(
                engine,
                &self.class,
                &target,
                receiver,
                &args[1..],
            )? {
                self.pending_result = Some(value);
                return Ok(None);
            }
        }
        if let Some(value) = crate::java::bootstrap::readers::invoke(
            engine,
            &self.class,
            &target,
            receiver,
            instruction as u8,
            &args[1..],
        )? {
            self.pending_result = Some(value);
            return Ok(None);
        }
        if let Some(value) =
            modeled_collection_call(engine, &self.class, &target, receiver, &args, interface)?
        {
            self.pending_result = Some(value);
            return Ok(None);
        }
        if matches!(
            (instruction as u8, target.owner.as_str()),
            (0x72 | 0x78, "Ljava/util/List;") | (0x6e | 0x74, "Ljava/util/ArrayList;")
        ) && target.name == "add"
            && target.descriptor == crate::java::array_list::ADD
        {
            let dispatch = if interface {
                Dispatch::Interface
            } else {
                Dispatch::Virtual
            };
            let frame = list_add(engine, &self.class, &target, receiver, &args, dispatch)?;
            if frame.is_none() {
                self.pending_result = Some(super::Returned::Word(1));
            }
            return Ok(frame);
        }
        if interface {
            return self.invoke_interface(engine, &target, receiver, &args);
        }
        self.invoke_class_method(engine, instruction, target, receiver, &args)
    }

    fn invoke_run(
        &mut self,
        engine: &mut Engine,
        dispatch: Dispatch,
        target: &droidvm_apk::dex::MemberReference,
        receiver: u64,
    ) -> Result<Option<Frame<'a>>, Error> {
        let frame = super::thread_run::frame(engine, &self.class, target, receiver, dispatch)?;
        if frame.is_none() {
            self.pending_result = Some(super::Returned::Void);
        }
        Ok(frame)
    }

    fn invoke_thread_method(
        &mut self,
        engine: &mut Engine,
        dispatch: Dispatch,
        target: &droidvm_apk::dex::MemberReference,
        receiver: u64,
        args: &[Register],
    ) -> Result<Option<Frame<'a>>, Error> {
        use crate::java::{linking, thread_current};
        if receiver == 0 && matches!(dispatch, Dispatch::Virtual) {
            check_null_virtual(engine, target)?;
        }
        let (owner, index) =
            linking::virtual_method(engine, &self.class, target, receiver, dispatch)?;
        if owner != "java/lang/Thread" {
            return resolved_frame(engine, owner, index, args).map(Some);
        }
        self.pending_result = Some(if target.name == "start" {
            crate::java::thread_start::start(engine, receiver)?;
            super::Returned::Void
        } else {
            // Android 16 Thread.java:1365. The native peer is published at start and cleared on exit.
            if !thread_current::declared(engine, &owner, "isAlive", "()Z", false)? {
                return Err(Error::InvalidJavaMethod("missing Thread.isAlive".into()));
            }
            super::Returned::Word(u32::from(
                thread_current::native_peer(engine, receiver)? != 0,
            ))
        });
        Ok(None)
    }

    fn invoke_class_method(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
        target: droidvm_apk::dex::MemberReference,
        receiver: u64,
        args: &[Register],
    ) -> Result<Option<Frame<'a>>, Error> {
        let is_super = matches!(instruction as u8, 0x6f | 0x75);
        if is_super && self.method.access_flags & 8 != 0 {
            return Err(self.invalid("invoke-super from static caller"));
        }
        let dispatch = if is_super {
            Dispatch::Super
        } else {
            Dispatch::Virtual
        };
        if handler_send::matches(&target) {
            return handler_send::invoke(self, engine, &target, receiver, args, dispatch);
        }
        if matches!(
            (target.name.as_str(), target.descriptor.as_str()),
            ("start", "()V") | ("isAlive", "()Z")
        ) {
            return self.invoke_thread_method(engine, dispatch, &target, receiver, args);
        }
        if target.name == "run" && target.descriptor == "()V" {
            return self.invoke_run(engine, dispatch, &target, receiver);
        }
        if target.name == "attachInfo"
            && target.descriptor == crate::java::bootstrap::provider::ATTACH
        {
            let frame = provider::invoke(engine, &self.class, &target, receiver, args, dispatch)?;
            if frame.is_none() {
                self.pending_result = Some(super::Returned::Void);
            }
            return Ok(frame);
        }
        if super::factory::matches_target(&target) {
            return self.invoke_factory(engine, &target, args, dispatch);
        }
        if super::activity_callbacks::matches_target(&target) {
            let result = super::activity_callbacks::invoke(
                engine,
                &self.class,
                &target,
                receiver,
                args,
                dispatch,
            )?;
            if result.is_none() {
                self.pending_result = Some(super::Returned::Void);
            }
            return Ok(result);
        }
        if on_create::matches_target(&target) {
            let result = on_create::frame(engine, &self.class, &target, receiver, dispatch)?;
            if result.is_none() {
                self.pending_result = Some(super::Returned::Void);
            }
            return Ok(result);
        }
        // D8 can name a concrete subclass even for an inherited Handler body.
        if matches!(target.name.as_str(), "handleMessage" | "dispatchMessage")
            && target.descriptor == crate::java::bootstrap::handler::HANDLE
        {
            let result = handler_frame(engine, &self.class, &target, args, dispatch)?;
            if result.is_none() {
                self.pending_result = Some(super::Returned::Void);
            }
            return Ok(result);
        }
        if crate::java::bootstrap::uri::accessors::matches(&target) {
            if receiver == 0 {
                check_null_virtual(engine, &target)?;
            }
            let (owner, index) = crate::java::linking::virtual_method(
                engine,
                &self.class,
                &target,
                receiver,
                dispatch,
            )?;
            let id = crate::java::bootstrap::uri::accessors::read(engine, receiver, &owner, index)?;
            self.pending_result = Some(super::Returned::Reference(id));
            return Ok(None);
        }
        if sqlite::matches(&target) {
            return sqlite::invoke(self, engine, &target, receiver, args, dispatch);
        }
        if context::is_query(&target)
            || (target.name == "getSystemService"
                && target.descriptor == "(Ljava/lang/String;)Ljava/lang/Object;")
        {
            return context::query(self, engine, &target, receiver, &args[1..], dispatch);
        }
        if is_super {
            let owner = crate::java::classes::name(&target.owner)?;
            if crate::java::bootstrap::owns(&owner) {
                return Err(Error::JavaLinkingUnavailable(
                    "bootstrap invoke-super".into(),
                ));
            }
            return managed(engine, &self.class, &target, args, dispatch).map(Some);
        }
        if target.owner == "Ljava/lang/Object;" && target.name == "equals" {
            return self.object_equals(engine, instruction, &target, receiver, args);
        }
        self.invoke_virtual_body(engine, target, receiver, args)
    }

    fn invoke_virtual_body(
        &mut self,
        engine: &mut Engine,
        target: droidvm_apk::dex::MemberReference,
        receiver: u64,
        args: &[Register],
    ) -> Result<Option<Frame<'a>>, Error> {
        if matches!(
            target.owner.as_str(),
            "Ldalvik/system/DexFile;" | "Ldalvik/system/DexPathList$NativeLibraryElement;"
        ) {
            check_path_access(engine, &self.class, &target, receiver)?;
        }
        if receiver == 0 {
            check_null_virtual(engine, &target)?;
        }
        if matches!(
            target.owner.as_str(),
            "Lorg/json/JSONArray;" | "Lorg/json/JSONObject;"
        ) {
            if let Some(result) =
                crate::java::json_array::invoke(engine, &self.class, &target, receiver, &args[1..])?
            {
                self.pending_result = Some(result);
                return Ok(None);
            }
        }
        if let Some(result) = super::jni_virtual::invoke(engine, &target, receiver, &args[1..])? {
            self.pending_result = Some(result);
            return Ok(None);
        }
        let class = crate::java::classes::name(&target.owner)?;
        if !crate::java::bootstrap::owns(&class) {
            return managed(engine, &self.class, &target, args, Dispatch::Virtual).map(Some);
        }
        let caller = format!(
            "{}->{}{}",
            self.class, self.method.name, self.method.descriptor
        );
        if class == "java/lang/Object" && target.name == "hashCode" && target.descriptor == "()I" {
            let ty = crate::java::assignability::reference_descriptor(engine, receiver)
                .unwrap_or_else(|_| "unknown".into());
            return Err(Error::JavaLinkingUnavailable(format!(
                "unresolved {}->{}{} at {caller} code unit {} (receiver={receiver:#x}, type={ty})",
                target.owner, target.name, target.descriptor, self.pc
            )));
        }
        Err(Error::JavaInvocationUnavailable {
            caller,
            pc: self.pc,
            class: target.owner,
            method: target.name,
            descriptor: target.descriptor,
        })
    }
}

pub(super) fn modeled_bootstrap_interface(
    e: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<super::Returned>, Error> {
    let (owner, _) = crate::java::linking::virtual_method(
        e,
        caller,
        target,
        receiver,
        Dispatch::Interface,
    )?;
    let class = &e.java_methods.classes[&owner];
    if class.source.is_some() || class.bootstrap_shape.is_none() {
        return Ok(None);
    }
    if let Some(result) = crate::java::boxed::invoke_virtual(e, target, receiver, args)? {
        return Ok(Some(result));
    }
    if crate::strings::is_string(e, receiver)
        && target.owner == "Ljava/lang/Comparable;"
        && target.name == "compareTo"
        && target.descriptor == "(Ljava/lang/Object;)I"
    {
        return super::jni_virtual::invoke(e, target, receiver, args);
    }
    Ok(None)
}

fn list_add(
    e: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    use crate::java::{array_list, classes, constructors::throwable, linking, types};
    let symbolic = classes::name(&target.owner)?;
    let expected = array_list::definition(&symbolic)
        .ok_or_else(|| Error::InvalidJavaMethod("unknown list owner".into()))?;
    if !e.java_methods.classes.get(&symbolic).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == expected.name
                    && m.descriptor == expected.descriptor
                    && m.access_flags == expected.access_flags
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod("invalid list declaration".into()));
    }
    let item = match args {
        [_, Register::Reference(id)] => *id,
        [_, Register::Word(0)] => 0,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "expected list element reference".into(),
            ))
        }
    };
    if receiver == 0 {
        let kind = if symbolic == "java/util/List" {
            "interface"
        } else {
            "virtual"
        };
        let method = types::pretty_method(target)?;
        let msg = format!("Attempt to invoke {kind} method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &msg)?,
        });
    }
    let (owner, index) = linking::virtual_method(e, caller, target, receiver, dispatch)?;
    if owner != "java/util/ArrayList" {
        return resolved_frame(e, owner, index, args).map(Some);
    }
    let method = &e.java_methods.classes[&owner].definition.methods[index];
    if method.access_flags != 1 || method.code.is_some() {
        return Err(Error::InvalidJavaMethod(
            "invalid ArrayList.add implementation".into(),
        ));
    }
    array_list::append(e, receiver, item)?;
    Ok(None)
}

pub(super) fn handler_frame(
    e: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    let reference = |reg: &Register| match reg {
        Register::Reference(value) => Ok(*value),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod(
            "expected Handler reference argument".into(),
        )),
    };
    let [receiver, message] = args else {
        return Err(Error::InvalidJavaMethod(
            "expected Handler and Message".into(),
        ));
    };
    let id = reference(receiver)?;
    if id == 0 {
        check_null_virtual(e, target)?;
    }
    if !crate::java::assignability::reference(e, reference(message)?, "Landroid/os/Message;")? {
        return Err(Error::InvalidJavaMethod("invalid Message argument".into()));
    }
    let (owner, index) = crate::java::linking::virtual_method(e, caller, target, id, dispatch)?;
    if owner == "android/os/Handler" {
        let class = &e.java_methods.classes[&owner];
        let method = &class.definition.methods[index];
        if class.source.is_some()
            || class.bootstrap_shape.is_none()
            || method.access_flags != 1
            || method.code.is_some()
            || method.name != target.name
            || !matches!(method.name.as_str(), "handleMessage" | "dispatchMessage")
            || method.descriptor != crate::java::bootstrap::handler::HANDLE
        {
            return Err(Error::InvalidJavaMethod(
                "unexpected Handler declaration".into(),
            ));
        }
        if method.name == "dispatchMessage" {
            return super::message_dispatch::body(e, id, reference(message)?);
        }
        return Ok(None);
    }
    resolved_frame(e, owner, index, args).map(Some)
}

pub(super) fn managed(
    engine: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Frame<'static>, Error> {
    let Some(Register::Reference(receiver)) = args.first() else {
        return Err(Error::InvalidJavaObject("invalid virtual receiver".into()));
    };
    let (owner, index) =
        crate::java::linking::virtual_method(engine, caller, target, *receiver, dispatch)?;
    resolved_frame(engine, owner, index, args)
}

pub(super) fn resolved_frame(
    engine: &mut Engine,
    owner: String,
    index: usize,
    args: &[Register],
) -> Result<Frame<'static>, Error> {
    let class = &engine.java_methods.classes[&owner];
    let source = class
        .source
        .clone()
        .ok_or_else(|| Error::JavaLinkingUnavailable("virtual target lacks DEX source".into()))?;
    super::prepare_frame(
        super::Cow::Owned(owner),
        super::MethodRef::Loaded(class.definition.clone(), index),
        Some(super::SourceRef::Loaded(source)),
        args,
        Some(engine),
        false,
    )
}

// ART common_throws.cc:451–459. Resolve a public declaration before
// deciding that a null receiver should produce a catchable exception.
// JNI can resolve package-private methods directly, but managed callers
// need the same package and defining loader before receiver checks.
fn check_path_access(
    e: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
) -> Result<(), Error> {
    use crate::java::{classes, constructors::throwable, types};
    let owner = classes::name(&target.owner)?;
    let Some(class) = e.java_methods.classes.get(&owner) else {
        return Ok(());
    };
    let Some(method) = class
        .definition
        .methods
        .iter()
        .find(|m| m.name == target.name && m.descriptor == target.descriptor)
    else {
        return Ok(());
    };
    if class.definition.access_flags & method.access_flags & 1 == 0
        && !classes::same_package(caller, &owner)
    {
        return Err(Error::InvalidJavaMethod(
            "inaccessible loader method".into(),
        ));
    }
    if receiver == 0 {
        let method = types::pretty_method(target)?;
        let message =
            format!("Attempt to invoke virtual method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &message)?,
        });
    }
    Ok(())
}

pub(super) fn check_null_virtual(
    e: &mut Engine,
    target: &droidvm_apk::dex::MemberReference,
) -> Result<(), Error> {
    use crate::java::{bootstrap, classes, constructors::throwable, types};
    let owner = classes::name(&target.owner)?;
    if !bootstrap::owns(&owner) || target.name.starts_with('<') {
        return Ok(());
    }
    let Some(class) = e.java_methods.classes.get(&owner) else {
        return Ok(());
    };
    if !bootstrap::class_query_declared(e, &owner, &target.name, &target.descriptor)?
        && (class.source.is_some()
            || class.bootstrap_shape.is_none()
            || class.definition.access_flags & 0x201 != 1
            || !class.definition.methods.iter().any(|m| {
                m.name == target.name
                    && m.descriptor == target.descriptor
                    && m.access_flags & 9 == 1
            }))
    {
        return Ok(());
    }
    let method = types::pretty_method(target)?;
    let message = format!("Attempt to invoke virtual method '{method}' on a null object reference");
    Err(Error::UncaughtJavaException {
        object: throwable::null_with_message(e, &message)?,
    })
}

/// Enter a modeled collection method on an already constructed receiver.
///
/// `args` still includes the receiver in `registers[0]`, matching the shape
/// `invocation_target` produces.
pub(super) fn modeled_collection_call(
    engine: &mut Engine,
    class: &str,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    args: &[Register],
    interface: bool,
) -> Result<Option<super::Returned>, Error> {
    if args.len() == 1 {
        if let Some(value) = super::cow::as_list::query(engine, class, target, receiver, interface)?
        {
            return Ok(Some(value));
        }
    }
    if let Some(value) = crate::java::bootstrap::uri::list::query(
        engine,
        class,
        target,
        receiver,
        &args[1..],
        interface,
    )? {
        return Ok(Some(value));
    }
    if let Some(value) = super::network_interface::invoke(engine, target, receiver, &args[1..])? {
        return Ok(Some(value));
    }
    if let Some(value) =
        super::hash_set::invoke_call(engine, class, target, receiver, &args[1..], interface)?
    {
        return Ok(Some(value));
    }
    if let Some(value) =
        super::synchronized_list::invoke(engine, class, target, receiver, &args[1..], interface)?
    {
        return Ok(Some(value));
    }
    if let Some(value) =
        crate::java::array_list::invoke(engine, class, target, receiver, &args[1..], interface)?
    {
        return Ok(Some(value));
    }
    if args.len() == 1
        && matches!(
            target.name.as_str(),
            "size"
                | "isEmpty"
                | "iterator"
                | "hasNext"
                | "next"
                | "hasMoreElements"
                | "nextElement"
        )
    {
        return super::cow::invoke(engine, class, target, receiver, interface);
    }
    Ok(None)
}
