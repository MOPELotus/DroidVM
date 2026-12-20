//! Host entry into a method already published by `RegisterNatives`.
//!
//! Android 16 ART `runtime/jni/jni_internal.cc` passes `(JNIEnv*, jclass|jobject, ...)`.
//! AAPCS64 fills the general and SIMD register banks independently and spills the
//! remainder to the caller's stack in declaration order. Only an explicitly
//! registered binding is callable; nothing else is guessed.
use super::{
    archive, assignability, classes, registration, validate_lookup, Descriptor, Key, Type,
};
use crate::{jni, Engine, Error, RegisterARM64};
use droidvm_apk::dex::MemberReference;
use std::sync::Arc;

/// Instruction budget for one host-initiated native call.
const BUDGET: usize = 30_000_000;

const GP: [RegisterARM64; 8] = [
    RegisterARM64::X0,
    RegisterARM64::X1,
    RegisterARM64::X2,
    RegisterARM64::X3,
    RegisterARM64::X4,
    RegisterARM64::X5,
    RegisterARM64::X6,
    RegisterARM64::X7,
];
const FP: [RegisterARM64; 8] = [
    RegisterARM64::D0,
    RegisterARM64::D1,
    RegisterARM64::D2,
    RegisterARM64::D3,
    RegisterARM64::D4,
    RegisterARM64::D5,
    RegisterARM64::D6,
    RegisterARM64::D7,
];
const FS: [RegisterARM64; 8] = [
    RegisterARM64::S0,
    RegisterARM64::S1,
    RegisterARM64::S2,
    RegisterARM64::S3,
    RegisterARM64::S4,
    RegisterARM64::S5,
    RegisterARM64::S6,
    RegisterARM64::S7,
];

/// One argument in the declared Java type of the bound native method.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeArgument {
    Boolean(bool),
    Byte(i8),
    Char(u16),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    /// A VM object identity, a JNI handle or null.
    Reference(u64),
}

/// The declared result of the bound native method.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeReturn {
    Void,
    Boolean(bool),
    Byte(i8),
    Char(u16),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    /// A VM object identity or null. Handles are resolved before return.
    Reference(u64),
}

enum Slot {
    General(u64),
    Single(u32),
    Double(u64),
}

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}

/// Decode one DEX return value against the declared result type.
///
/// The frame path reports what the body actually returned; a shape that
/// disagrees with the declaration is an error rather than a coerced value.
fn decode_java_return(
    result: Option<&Type>,
    returned: super::bytecode::Returned,
) -> Result<NativeReturn, Error> {
    Ok(match (result, returned) {
        (None, super::bytecode::Returned::Void) => NativeReturn::Void,
        (Some(Type::Primitive(b'Z')), super::bytecode::Returned::Word(v)) => {
            NativeReturn::Boolean(v != 0)
        }
        (Some(Type::Primitive(b'B')), super::bytecode::Returned::Word(v)) => {
            NativeReturn::Byte(v as i8)
        }
        (Some(Type::Primitive(b'C')), super::bytecode::Returned::Word(v)) => {
            NativeReturn::Char(v as u16)
        }
        (Some(Type::Primitive(b'S')), super::bytecode::Returned::Word(v)) => {
            NativeReturn::Short(v as i16)
        }
        (Some(Type::Primitive(b'I')), super::bytecode::Returned::Word(v)) => {
            NativeReturn::Int(v as i32)
        }
        (Some(Type::Primitive(b'F')), super::bytecode::Returned::Word(v)) => {
            NativeReturn::Float(f32::from_bits(v))
        }
        (Some(Type::Primitive(b'J')), super::bytecode::Returned::Wide(v)) => {
            NativeReturn::Long(v as i64)
        }
        (Some(Type::Primitive(b'D')), super::bytecode::Returned::Wide(v)) => {
            NativeReturn::Double(f64::from_bits(v))
        }
        (Some(Type::Object(_) | Type::Array(..)), super::bytecode::Returned::Reference(id)) => {
            NativeReturn::Reference(id)
        }
        _ => {
            return Err(invalid(
                "host java call result differs from the declaration",
            ))
        }
    })
}

fn type_descriptor(ty: &Type) -> String {
    match ty {
        Type::Primitive(kind) => char::from(*kind).to_string(),
        Type::Object(name) => format!("L{name};"),
        Type::Array(dimensions, leaf) => {
            format!(
                "{}{}",
                "[".repeat(usize::from(*dimensions)),
                type_descriptor(leaf)
            )
        }
    }
}

impl Engine {
    /// Allocate one instance of a loaded class for a host-initiated native
    /// call, without running any constructor.
    ///
    /// A registered instance method only needs a receiver of its declaring
    /// class: the native body reads and writes VM fields, and the DEX
    /// constructor is never reached. The allocation still initializes the
    /// class and installs its declared field defaults, so the instance is a
    /// real typed VM object and not an untyped handle.
    ///
    /// The result stays in the `Allocated` state. It is deliberately not a
    /// completed construction. JNI may invoke a concrete virtual method,
    /// but this does not authorize ordinary DEX dispatch on the receiver.
    pub fn allocate_native_receiver(&mut self, class: &str) -> Result<u64, Error> {
        self.allocate_native_argument(class, false)
    }

    /// Allocate one unconstructed instance of an abstract class or interface
    /// to pass as a native argument.
    ///
    /// A published initialization sequence passes callback and channel
    /// arguments that the APK declares as an interface or an abstract class.
    /// No implementation exists in the package and a reference implementation
    /// never supplies one: it hands the native body an opaque object and
    /// answers any callback from the host side.
    ///
    /// The instance is a real typed VM object with the declared field defaults
    /// of its hierarchy. Abstract and interface handles still need an explicit
    /// callback registration because they lack a concrete implementation.
    pub fn allocate_native_argument(
        &mut self,
        class: &str,
        allow_abstract: bool,
    ) -> Result<u64, Error> {
        if class.is_empty() || class.contains(['.', ';', '[', '\0']) {
            return Err(invalid("invalid receiver class name"));
        }
        archive::ensure_loaded(self, class)?;
        let definition = &self.java_methods.classes[class].definition;
        if definition.name != format!("L{class};")
            || (!allow_abstract && definition.access_flags & (0x200 | 0x400) != 0)
        {
            return Err(invalid(
                "native receiver requires a concrete class descriptor",
            ));
        }
        if super::bootstrap::owns(class) {
            return Err(invalid("native receiver must be an application class"));
        }
        let object = if allow_abstract {
            super::instances::allocate_native_argument(self, class, &format!("L{class};"))
        } else {
            super::instances::allocate(self, class, &format!("L{class};"))
        }?;
        let instance = self
            .java_instances
            .values
            .get_mut(&object)
            .ok_or_else(|| invalid("native receiver allocation did not publish"))?;
        instance.host_native_handle = true;
        Ok(object)
    }

    /// Construct one application-class instance by running its real DEX `<init>`.
    /// Primitive types must match exactly. Multiple applicable reference
    /// overloads are ambiguous because host references have no declared type.
    pub fn construct_native_receiver(
        &mut self,
        class: &str,
        args: &[NativeArgument],
    ) -> Result<u64, Error> {
        if !jni::is_attached(self) || jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "construction requires an attached thread without a pending exception".into(),
            ));
        }
        if class.is_empty()
            || class.contains(['.', ';', '[', '\0'])
            || super::bootstrap::owns(class)
        {
            return Err(invalid("constructor requires an application class"));
        }
        archive::ensure_loaded(self, class)?;
        let definition = self.java_methods.classes[class].definition.clone();
        let owner = format!("L{class};");
        if definition.name != owner || definition.access_flags & 0x600 != 0 {
            return Err(invalid(
                "native receiver requires a concrete class descriptor",
            ));
        }
        let mut selected = None;
        'candidate: for method in definition.methods.iter().filter(|m| m.name == "<init>") {
            let signature = Descriptor::parse(&method.descriptor)?;
            if signature.parameters.len() != args.len() || signature.result.is_some() {
                continue;
            }
            let mut words = Vec::with_capacity(signature.parameter_units);
            for (parameter, arg) in signature.parameters.iter().zip(args) {
                let Some(value) = self.java_register(parameter, *arg)? else {
                    continue 'candidate;
                };
                words.extend(value);
            }
            if selected.is_some() {
                return Err(invalid("ambiguous <init> overload"));
            }
            selected = Some((method, words));
        }
        let (method, words) = selected.ok_or_else(|| invalid("no matching <init> overload"))?;
        let target = MemberReference {
            owner,
            name: method.name.clone(),
            descriptor: method.descriptor.clone(),
        };
        super::bytecode::jni_new::new_managed_instance(self, class, &target, words)
    }

    /// Enter one static Java method of an application class from the host.
    ///
    /// The method body is the real DEX code of the declared method: it runs
    /// through the same frame path a guest `invoke-static` uses, including
    /// class initialization and bytecode access control. Only a method whose
    /// declaring class, name and descriptor the APK really declares can be
    /// entered, and the arguments must match its declared parameters.
    ///
    /// This is how the host supplies an application state that the package
    /// itself sets through Java, such as a static base-directory setter.
    /// Nothing is written around the bytecode: the guest method performs its
    /// own `sput-object` under the same access rules it would have on a device.
    ///
    /// A guest exception is returned as an error with [`Error::uncaught_java_object`] and
    /// stays pending, exactly like a direct JNI call from an attached thread.
    pub fn call_static_java(
        &mut self,
        class: &str,
        name: &str,
        descriptor: &str,
        arguments: &[NativeArgument],
    ) -> Result<NativeReturn, Error> {
        validate_lookup(name, descriptor, true)?;
        let signature = Descriptor::parse(descriptor)?;
        if signature.parameters.len() != arguments.len() {
            return Err(invalid("java argument count differs from the descriptor"));
        }
        if !jni::is_attached(self) {
            return Err(Error::JniContext(
                "host java call requires an attached thread".into(),
            ));
        }
        if jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "host java call with a pending exception".into(),
            ));
        }
        if super::bootstrap::owns(class) {
            return Err(invalid("host java call requires an application class"));
        }
        let target = MemberReference {
            owner: format!("L{class};"),
            name: name.to_owned(),
            descriptor: descriptor.to_owned(),
        };
        // Link through the ordinary static resolution, so access control and
        // the declaration search are the guest's, not the host's.
        let owner = super::linking::static_method(self, class, &target)?;
        classes::initialize_engine(self, &owner, self.current_tid)
            .map_err(|err| self.report_java_exception(err))?;
        let entry = &self.java_methods.classes[&owner];
        let source = entry
            .source
            .clone()
            .ok_or_else(|| invalid("host java call target lacks DEX source"))?;
        let index = entry
            .definition
            .methods
            .iter()
            .position(|m| m.name == name && m.descriptor == descriptor)
            .ok_or_else(|| invalid("host java call declaration disappeared"))?;
        let mut registers = Vec::with_capacity(signature.parameter_units);
        for (parameter, argument) in signature.parameters.iter().zip(arguments) {
            registers.extend(self.java_register(parameter, *argument)?.ok_or_else(|| {
                invalid("java argument differs from the declared parameter type")
            })?);
        }
        let returned = super::bytecode::host_static_invoke(self, owner, index, source, &registers)
            .map_err(|err| self.report_java_exception(err))?;
        decode_java_return(signature.result.as_ref(), returned)
    }

    /// Enter one instance Java method of an application class from the host.
    ///
    /// The method body is the real DEX code, and the override is selected the
    /// way the guest would select it: `linking::virtual_method` walks the
    /// receiver's real class hierarchy under the same access rules an
    /// `invoke-virtual` uses. A declared method is never entered directly, so
    /// the host cannot reach a declaration the guest could not.
    ///
    /// The receiver must be a constructed instance of the declared class; an
    /// unconstructed one is rejected rather than silently accepted, because the
    /// body may read fields a constructor would have set.
    ///
    /// A guest exception is returned as an error with [`Error::uncaught_java_object`] and
    /// stays pending, exactly like a direct JNI call from an attached thread.
    pub fn call_instance_java(
        &mut self,
        class: &str,
        name: &str,
        descriptor: &str,
        receiver: u64,
        arguments: &[NativeArgument],
    ) -> Result<NativeReturn, Error> {
        validate_lookup(name, descriptor, false)?;
        let signature = Descriptor::parse(descriptor)?;
        if signature.parameters.len() != arguments.len() {
            return Err(invalid("java argument count differs from the descriptor"));
        }
        if !jni::is_attached(self) {
            return Err(Error::JniContext(
                "host java call requires an attached thread".into(),
            ));
        }
        if jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "host java call with a pending exception".into(),
            ));
        }
        if class.is_empty()
            || class.contains(['.', ';', '[', '\0'])
            || super::bootstrap::owns(class)
        {
            return Err(invalid("host java call requires an application class"));
        }
        archive::ensure_loaded(self, class)?;
        let object = jni::resolve_reference(self, receiver)?;
        if object == 0 || !assignability::reference(self, object, &format!("L{class};"))? {
            return Err(invalid(
                "host java receiver is null or not an instance of the declaring class",
            ));
        }
        let constructed = self
            .java_instances
            .values
            .get(&object)
            .is_some_and(|v| v.construction == crate::java::instances::Construction::Complete);
        if !constructed {
            return Err(invalid("host java receiver is not constructed"));
        }
        let target = MemberReference {
            owner: format!("L{class};"),
            name: name.to_owned(),
            descriptor: descriptor.to_owned(),
        };
        let mut registers = Vec::with_capacity(signature.parameter_units + 1);
        registers.push(super::bytecode::Register::Reference(object));
        for (parameter, argument) in signature.parameters.iter().zip(arguments) {
            registers.extend(self.java_register(parameter, *argument)?.ok_or_else(|| {
                invalid("java argument differs from the declared parameter type")
            })?);
        }
        let returned = super::bytecode::host_instance_invoke(self, class, &target, &registers)
            .map_err(|err| self.report_java_exception(err))?;
        decode_java_return(signature.result.as_ref(), returned)
    }

    fn java_register(
        &mut self,
        parameter: &Type,
        argument: NativeArgument,
    ) -> Result<Option<Vec<super::bytecode::Register>>, Error> {
        use super::bytecode::Register;
        Ok(Some(match (parameter, argument) {
            (Type::Primitive(b'Z'), NativeArgument::Boolean(v)) => {
                vec![Register::Word(u32::from(v))]
            }
            (Type::Primitive(b'B'), NativeArgument::Byte(v)) => {
                vec![Register::Word(i32::from(v) as u32)]
            }
            (Type::Primitive(b'C'), NativeArgument::Char(v)) => vec![Register::Word(u32::from(v))],
            (Type::Primitive(b'S'), NativeArgument::Short(v)) => {
                vec![Register::Word(i32::from(v) as u32)]
            }
            (Type::Primitive(b'I'), NativeArgument::Int(v)) => vec![Register::Word(v as u32)],
            (Type::Primitive(b'F'), NativeArgument::Float(v)) => {
                vec![Register::Word(v.to_bits())]
            }
            (Type::Primitive(b'J'), NativeArgument::Long(v)) => {
                vec![Register::Word(v as u32), Register::Word((v >> 32) as u32)]
            }
            (Type::Primitive(b'D'), NativeArgument::Double(v)) => {
                let bits = v.to_bits();
                vec![
                    Register::Word(bits as u32),
                    Register::Word((bits >> 32) as u32),
                ]
            }
            (Type::Object(_) | Type::Array(..), NativeArgument::Reference(id)) => {
                let object = jni::resolve_reference(self, id)?;
                if object != 0
                    && !assignability::reference(self, object, &type_descriptor(parameter))?
                {
                    return Ok(None);
                }
                vec![Register::Reference(object)]
            }
            _ => return Ok(None),
        }))
    }

    /// Enter one registered native method from the host.
    ///
    /// The binding must still exist and still point into verified executable
    /// module code, and the declaring class must still declare the method as
    /// native. A static method takes `None` and initializes its class first; an
    /// instance method takes a constructed receiver of the declaring class.
    ///
    /// A guest exception is returned as an error with [`Error::uncaught_java_object`] and
    /// stays pending, exactly like a direct JNI call from an attached thread.
    pub fn call_bound_native(
        &mut self,
        class: &str,
        name: &str,
        descriptor: &str,
        receiver: Option<u64>,
        arguments: &[NativeArgument],
    ) -> Result<NativeReturn, Error> {
        let is_static = receiver.is_none();
        validate_lookup(name, descriptor, is_static)?;
        let signature = Descriptor::parse(descriptor)?;
        if signature.parameters.len() != arguments.len() {
            return Err(invalid("native argument count differs from the descriptor"));
        }
        if !jni::is_attached(self) {
            return Err(Error::JniContext(
                "host native call requires an attached thread".into(),
            ));
        }
        if jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "host native call with a pending exception".into(),
            ));
        }
        let key = Key {
            class: class.to_owned(),
            name: name.to_owned(),
            descriptor: descriptor.to_owned(),
            is_static,
        };
        let address = registration::bound_address(self, &key)?;
        archive::ensure_loaded(self, class)?;
        let definition = Arc::clone(&self.java_methods.classes[class].definition);
        let Some(method) = definition
            .methods
            .iter()
            .find(|m| m.name == name && m.descriptor == descriptor && m.access_flags & 0x100 != 0)
        else {
            return Err(invalid("bound native declaration is missing"));
        };
        if method.code.is_some()
            || method.access_flags & 0x400 != 0
            || (method.access_flags & 8 != 0) != is_static
        {
            return Err(invalid("bound native declaration changed"));
        }
        let target = if let Some(id) = receiver {
            if id == 0 || !assignability::reference(self, id, &format!("L{class};"))? {
                return Err(invalid(
                    "native receiver is null or not an instance of the declaring class",
                ));
            }
            id
        } else {
            classes::initialize_engine(self, class, self.current_tid)
                .map_err(|err| self.report_java_exception(err))?;
            self.intern_class(class)?
        };
        jni::install_jvm(self)?;
        let (env, _) = jni::install_env(self)?;
        let mut slots = Vec::with_capacity(arguments.len());
        for (parameter, argument) in signature.parameters.iter().zip(arguments) {
            slots.push(self.encode(parameter, *argument)?);
        }
        let sp = self.uc.reg_read(RegisterARM64::SP)?;
        let stack = self.place(&slots, sp)?;
        let mut returned = None;
        let result = self.with_execution(BUDGET, |engine, execution| {
            engine.uc.reg_write(RegisterARM64::X0, env)?;
            engine.uc.reg_write(RegisterARM64::X1, target)?;
            if let Some(base) = stack {
                engine.uc.reg_write(RegisterARM64::SP, base)?;
            }
            engine.execute_entry(execution, address, BUDGET)?;
            engine.check_guest_return(BUDGET)?;
            returned = Some(engine.decode(signature.result.as_ref())?);
            Ok(())
        });
        let restore = self.uc.reg_write(RegisterARM64::SP, sp);
        result.map_err(|err| self.report_java_exception(err))?;
        restore?;
        returned.ok_or_else(|| invalid("native entry produced no result"))
    }

    fn encode(&mut self, parameter: &Type, argument: NativeArgument) -> Result<Slot, Error> {
        Ok(match (parameter, argument) {
            (Type::Primitive(b'Z'), NativeArgument::Boolean(value)) => {
                Slot::General(u64::from(value))
            }
            (Type::Primitive(b'B'), NativeArgument::Byte(value)) => {
                Slot::General(i64::from(value) as u64)
            }
            (Type::Primitive(b'C'), NativeArgument::Char(value)) => Slot::General(u64::from(value)),
            (Type::Primitive(b'S'), NativeArgument::Short(value)) => {
                Slot::General(i64::from(value) as u64)
            }
            (Type::Primitive(b'I'), NativeArgument::Int(value)) => {
                Slot::General(i64::from(value) as u64)
            }
            (Type::Primitive(b'J'), NativeArgument::Long(value)) => Slot::General(value as u64),
            (Type::Primitive(b'F'), NativeArgument::Float(value)) => Slot::Single(value.to_bits()),
            (Type::Primitive(b'D'), NativeArgument::Double(value)) => Slot::Double(value.to_bits()),
            (Type::Object(_) | Type::Array(..), NativeArgument::Reference(id)) => {
                let object = jni::resolve_reference(self, id)?;
                if object != 0
                    && !assignability::reference(self, object, &type_descriptor(parameter))?
                {
                    return Err(invalid("native reference argument type mismatch"));
                }
                Slot::General(object)
            }
            _ => {
                return Err(invalid(
                    "native argument differs from the declared parameter type",
                ))
            }
        })
    }

    // AAPCS64: x0..x7 and v0..v7 are filled per argument class, and every
    // remaining argument takes the next eight-byte slot of the caller's
    // outgoing area. The area is reserved below the current stack pointer.
    fn place(&mut self, slots: &[Slot], sp: u64) -> Result<Option<u64>, Error> {
        let mut gp = 2_usize;
        let mut fp = 0_usize;
        let mut spill = Vec::new();
        for slot in slots {
            match slot {
                Slot::General(value) => {
                    if gp < GP.len() {
                        self.uc.reg_write(GP[gp], *value)?;
                        gp += 1;
                    } else {
                        spill.push(*value);
                    }
                }
                Slot::Single(bits) => {
                    if fp < FS.len() {
                        self.uc.reg_write(FS[fp], u64::from(*bits))?;
                        fp += 1;
                    } else {
                        spill.push(u64::from(*bits));
                    }
                }
                Slot::Double(bits) => {
                    if fp < FP.len() {
                        self.uc.reg_write(FP[fp], *bits)?;
                        fp += 1;
                    } else {
                        spill.push(*bits);
                    }
                }
            }
        }
        if spill.is_empty() {
            return Ok(None);
        }
        let bytes = spill.len() as u64 * 8;
        let base = sp
            .checked_sub(bytes)
            .map(|value| value & !15)
            .ok_or_else(|| Error::Allocation("native argument stack overflow".into()))?;
        for (index, value) in spill.iter().enumerate() {
            self.write_u64(base + index as u64 * 8, *value)?;
        }
        Ok(Some(base))
    }

    fn decode(&mut self, result: Option<&Type>) -> Result<NativeReturn, Error> {
        Ok(match result {
            None => NativeReturn::Void,
            Some(Type::Primitive(b'Z')) => NativeReturn::Boolean(self.reg(0)? as u8 != 0),
            Some(Type::Primitive(b'B')) => NativeReturn::Byte(self.reg(0)? as u8 as i8),
            Some(Type::Primitive(b'C')) => NativeReturn::Char(self.reg(0)? as u16),
            Some(Type::Primitive(b'S')) => NativeReturn::Short(self.reg(0)? as u16 as i16),
            Some(Type::Primitive(b'I')) => NativeReturn::Int(self.reg(0)? as u32 as i32),
            Some(Type::Primitive(b'J')) => NativeReturn::Long(self.reg(0)? as i64),
            Some(Type::Primitive(b'F')) => {
                NativeReturn::Float(f32::from_bits(self.uc.reg_read(RegisterARM64::S0)? as u32))
            }
            Some(Type::Primitive(b'D')) => {
                NativeReturn::Double(f64::from_bits(self.uc.reg_read(RegisterARM64::D0)?))
            }
            Some(ty @ (Type::Object(_) | Type::Array(..))) => {
                let object = jni::resolve_reference(self, self.reg(0)?)?;
                if object != 0 && !assignability::reference(self, object, &type_descriptor(ty))? {
                    return Err(invalid("native reference result type mismatch"));
                }
                NativeReturn::Reference(object)
            }
            Some(Type::Primitive(_)) => return Err(invalid("unsupported native result type")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes::RuntimeClass, classes::State, instances};
    use crate::{elf::CodePages, startup::Image, Module};
    use droidvm_apk::dex::{Class, Method};

    const OWNER: &str = "test/Native";

    fn engine(attached: bool) -> (Engine, u64) {
        let mut e = Engine::new().unwrap();
        let size = 0x2000;
        let base = e.reserve_module(size).unwrap();
        e.push_module(Module {
            name: "native-call.so".into(),
            base,
            size,
        })
        .unwrap();
        e.startup.insert(
            base,
            Image::synthetic(base, size, CodePages::synthetic(vec![0..0x1000, 0..0])),
        );
        e.java_methods.classes.insert(
            OWNER.into(),
            RuntimeClass::new(Class {
                name: format!("L{OWNER};"),
                parent: Some("Ljava/lang/Object;".into()),
                interfaces: vec![],
                access_flags: 1,
                static_values_offset: 0,
                fields: vec![],
                methods: vec![],
            })
            .unwrap(),
        );
        if attached {
            jni::install_jvm(&mut e).unwrap();
            jni::install_env(&mut e).unwrap();
        }
        (e, base)
    }

    fn words(e: &mut Engine, pc: u64, words: &[u32]) {
        for (index, word) in words.iter().enumerate() {
            e.write_u32(pc + index as u64 * 4, *word).unwrap();
        }
    }

    // Declare one native method and publish it through the real JNI slot.
    fn bind(e: &mut Engine, name: &str, descriptor: &str, is_static: bool, address: u64) {
        let class = e.java_methods.classes.get_mut(OWNER).unwrap();
        let definition = Arc::get_mut(&mut class.definition).unwrap();
        definition.methods.push(Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: if is_static { 0x109 } else { 0x101 },
            code: None,
        });
        let mirror = e.intern_class(OWNER).unwrap();
        let table = e.alloc_data(24, 8).unwrap();
        let text = format!("{name}\0{descriptor}\0");
        let start = e.alloc_data(text.len() as u64, 8).unwrap();
        e.write(start, text.as_bytes()).unwrap();
        e.write_u64(table, start).unwrap();
        e.write_u64(table + 8, start + name.len() as u64 + 1)
            .unwrap();
        e.write_u64(table + 16, address).unwrap();
        e.uc.reg_write(RegisterARM64::X1, mirror).unwrap();
        e.uc.reg_write(RegisterARM64::X2, table).unwrap();
        e.uc.reg_write(RegisterARM64::X3, 1).unwrap();
        jni::call(e, 215).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        assert!(jni::pending(e).is_none());
    }

    #[test]
    fn static_call_places_register_arguments_and_initializes_the_owner() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        // add x0, x2, x3 ; ret
        words(&mut e, pc, &[0x8b03_0040, 0xd65f_03c0]);
        bind(&mut e, "sum", "(II)I", true, pc);
        let result = e
            .call_bound_native(
                OWNER,
                "sum",
                "(II)I",
                None,
                &[NativeArgument::Int(2), NativeArgument::Int(40)],
            )
            .unwrap();
        assert_eq!(result, NativeReturn::Int(42));
        assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
        assert!(jni::pending(&e).is_none());
    }

    #[test]
    fn arguments_beyond_the_register_banks_spill_to_the_caller_stack() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        // ldr x4, [sp] ; add x0, x2, x4 ; ret
        words(&mut e, pc, &[0xf940_03e4, 0x8b04_0040, 0xd65f_03c0]);
        bind(&mut e, "seventh", "(IIIIIII)I", true, pc);
        let arguments = [1, 2, 3, 4, 5, 6, 7].map(NativeArgument::Int);
        assert_eq!(
            e.call_bound_native(OWNER, "seventh", "(IIIIIII)I", None, &arguments)
                .unwrap(),
            NativeReturn::Int(8)
        );
    }

    #[test]
    fn instance_call_passes_the_receiver_and_decodes_reference_results() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        // mov x0, x1 ; ret
        words(&mut e, pc, &[0xaa01_03e0, 0xd65f_03c0]);
        bind(&mut e, "self", "()Ljava/lang/Object;", false, pc);
        let receiver = instances::allocate(&mut e, OWNER, &format!("L{OWNER};")).unwrap();
        let result = e
            .call_bound_native(OWNER, "self", "()Ljava/lang/Object;", Some(receiver), &[])
            .unwrap();
        assert_eq!(result, NativeReturn::Reference(receiver));
    }

    #[test]
    fn floating_point_arguments_and_results_use_the_simd_bank() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        words(&mut e, pc, &[0xd65f_03c0]);
        bind(&mut e, "echoFloat", "(F)F", true, pc);
        bind(&mut e, "echoDouble", "(D)D", true, pc);
        assert_eq!(
            e.call_bound_native(
                OWNER,
                "echoFloat",
                "(F)F",
                None,
                &[NativeArgument::Float(1.5)]
            )
            .unwrap(),
            NativeReturn::Float(1.5)
        );
        assert_eq!(
            e.call_bound_native(
                OWNER,
                "echoDouble",
                "(D)D",
                None,
                &[NativeArgument::Double(-2.25)]
            )
            .unwrap(),
            NativeReturn::Double(-2.25)
        );
    }

    #[test]
    fn unbound_mismatched_and_unattached_calls_never_enter_guest_code() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        words(&mut e, pc, &[0xd65f_03c0]);
        bind(&mut e, "noop", "()V", true, pc);
        bind(&mut e, "takes", "(I)V", true, pc);
        assert!(matches!(
            e.call_bound_native(OWNER, "missing", "()V", None, &[]),
            Err(Error::NativeBindingUnavailable { .. })
        ));
        // A different descriptor is a different binding, even with a matching count.
        assert!(matches!(
            e.call_bound_native(OWNER, "noop", "(I)V", None, &[NativeArgument::Int(1)]),
            Err(Error::NativeBindingUnavailable { .. })
        ));
        // The argument count is checked before any binding lookup.
        assert!(matches!(
            e.call_bound_native(OWNER, "noop", "()V", None, &[NativeArgument::Int(1)]),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert!(matches!(
            e.call_bound_native(
                OWNER,
                "takes",
                "(I)V",
                None,
                &[NativeArgument::Boolean(true)]
            ),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert!(e
            .call_bound_native(OWNER, "noop", "()V", Some(1), &[])
            .is_err());
        assert_eq!(e.registry.0.len(), 2);

        let (mut detached, base) = engine(false);
        let pc = base + 0x100;
        words(&mut detached, pc, &[0xd65f_03c0]);
        bind(&mut detached, "noop", "()V", true, pc);
        assert!(matches!(
            detached.call_bound_native(OWNER, "noop", "()V", None, &[]),
            Err(Error::JniContext(_))
        ));
    }

    #[test]
    fn allocated_receivers_are_typed_unconstructed_instances() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        // mov x0, x1 ; ret
        words(&mut e, pc, &[0xaa01_03e0, 0xd65f_03c0]);
        bind(&mut e, "self", "()Ljava/lang/Object;", false, pc);

        let receiver = e.allocate_native_receiver(OWNER).unwrap();
        let instance = &e.java_instances.values[&receiver];
        assert_eq!(instance.class, OWNER);
        assert_eq!(instance.construction, instances::Construction::Allocated);
        assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
        // Two allocations are distinct objects of the same class.
        assert_ne!(receiver, e.allocate_native_receiver(OWNER).unwrap());

        // The unconstructed receiver is still a valid native receiver.
        assert_eq!(
            e.call_bound_native(OWNER, "self", "()Ljava/lang/Object;", Some(receiver), &[])
                .unwrap(),
            NativeReturn::Reference(receiver)
        );
    }

    #[test]
    fn receiver_allocation_rejects_bootstrap_abstract_and_malformed_names() {
        let (mut e, _base) = engine(true);
        for class in [
            "",
            "java/lang/String",
            "java/lang/Object",
            "test/Native;",
            "test.Native",
            "[Ltest/Native;",
        ] {
            assert!(
                e.allocate_native_receiver(class).is_err(),
                "accepted {class}"
            );
        }
        // An interface declaration is rejected even though it is loaded.
        e.java_methods.classes.insert(
            "test/Iface".into(),
            RuntimeClass::new(Class {
                name: "Ltest/Iface;".into(),
                parent: Some("Ljava/lang/Object;".into()),
                interfaces: vec![],
                access_flags: 0x601,
                static_values_offset: 0,
                fields: vec![],
                methods: vec![],
            })
            .unwrap(),
        );
        assert!(e.allocate_native_receiver("test/Iface").is_err());
        assert!(e.allocate_native_receiver("test/Absent").is_err());
    }

    #[test]
    fn a_binding_outside_executable_module_code_is_rejected() {
        let (mut e, base) = engine(true);
        let pc = base + 0x100;
        words(&mut e, pc, &[0xd65f_03c0]);
        bind(&mut e, "data", "()V", true, base + 0x1000);
        assert!(matches!(
            e.call_bound_native(OWNER, "data", "()V", None, &[]),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert!(e.bound_natives().is_err());
    }
}
