//! Initial DEX execution core. Unsupported operations never yield a successful return.
use crate::Error;
use droidvm_apk::dex::{Code, Method};
mod branches;
#[cfg(test)]
mod builder_jni_tests;
mod class_constants;
pub(super) mod cow;
#[cfg(test)]
mod dex_file_jni_tests;
#[cfg(test)]
mod dex_path_jni_tests;
mod exceptions;
pub(super) mod factory;
#[cfg(test)]
mod file_jni_tests;
mod filled;
mod float_ops;
mod handler_layout;
pub(super) mod hash_set;
mod instance_fields;
mod int_ops;
mod jni_direct;
pub(super) mod jni_new;
pub(super) mod network_interface;
pub(super) mod string_format;
pub(super) mod string_split;
pub(super) mod synchronized_list;
pub(super) use jni_new::new_public_instance;
pub(super) mod activity_callbacks;
#[cfg(test)]
mod jni_reference_tests;
pub(super) mod jni_static;
mod jni_values;
mod jni_varargs;
pub(super) mod jni_virtual;
mod literals;
mod long_ops;
mod managed_constructor;
pub(super) mod message_dispatch;
mod native_virtual;
mod primitive_elements;
mod returns;
pub(super) mod system_properties;
pub(super) mod thread_run;
mod type_checks;
pub(in crate::java) use returns::Returned;
use std::{borrow::Cow, ops::Deref, sync::Arc};

type StaticFieldAccess = (usize, u8, u16);

/// Returns every direct DEX sget/sput instruction in code order as
/// (16-bit code unit offset, opcode, field index in the caller's DEX).
/// Includes unreachable instructions. Field resolution is left to the caller.
/// A layout error gives the offending code unit offset and reason.
pub fn dex_static_field_accesses(
    units: &[u16],
) -> Result<Vec<StaticFieldAccess>, (usize, &'static str)> {
    let layout = branches::Layout::decode(units)?;
    let mut accesses = Vec::new();
    for (pc, &unit) in units.iter().enumerate() {
        let opcode = unit as u8;
        if matches!(opcode, 0x60..=0x6d) && layout.is_instruction(pc) {
            // All fourteen format 21c instructions occupy two validated units.
            accesses.push((pc, opcode, units[pc + 1]));
        }
    }
    Ok(accesses)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::java) enum Register {
    Uninitialized,
    Word(u32),
    Reference(u64),
}
// NewObject and CallStatic*Method have the same three fixed arguments
// (env, class, method ID), followed by one of the three JNI argument forms.
fn jni_method(engine: &crate::Engine) -> Result<super::Key, Error> {
    method_at(engine, 1)
}

fn method_at(engine: &crate::Engine, index: u32) -> Result<super::Key, Error> {
    let id = engine.arg(index)?;
    engine
        .java_methods
        .ids
        .iter()
        .find_map(|(key, found)| (*found == id).then(|| key.clone()))
        .ok_or_else(|| Error::InvalidJavaMethod("unknown JNI method ID".into()))
}

fn jni_arguments(
    engine: &crate::Engine,
    variant: u32,
    params: &[super::Type],
) -> Result<Vec<Register>, Error> {
    arguments_at(engine, variant, params, 3)
}

fn arguments_at(
    engine: &crate::Engine,
    variant: u32,
    params: &[super::Type],
    first_gp: u32,
) -> Result<Vec<Register>, Error> {
    match variant {
        0 => jni_direct::decode(engine, params, first_gp),
        1 => jni_varargs::decode(engine, engine.reg(first_gp)?, params),
        2 => jni_values::decode(engine, engine.reg(first_gp)?, params),
        _ => Err(Error::InvalidJavaMethod(
            "invalid JNI invocation variant".into(),
        )),
    }
}
enum MethodRef<'a> {
    Borrowed(&'a Method),
    Loaded(Arc<droidvm_apk::dex::Class>, usize),
}
impl Deref for MethodRef<'_> {
    type Target = Method;
    fn deref(&self) -> &Method {
        match self {
            Self::Borrowed(method) => method,
            Self::Loaded(class, index) => &class.methods[*index],
        }
    }
}
enum SourceRef<'a> {
    Borrowed(&'a super::source::Source),
    Loaded(Arc<super::source::Source>),
}
impl Deref for SourceRef<'_> {
    type Target = super::source::Source;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Borrowed(source) => source,
            Self::Loaded(source) => source,
        }
    }
}
struct Frame<'a> {
    class: Cow<'a, str>,
    method: MethodRef<'a>,
    source: Option<SourceRef<'a>>,
    registers: Vec<Register>,
    pc: usize,
    pending_result: Option<Returned>,
    constructor: Option<managed_constructor::Receiver>,
}
enum Arithmetic {
    Advance(usize),
    DivideByZero,
}
enum Outcome<'a> {
    Returned(Returned),
    Call(Frame<'a>),
    Thrown(u64),
}
impl<'a> Frame<'a> {
    fn code(&self) -> &Code {
        self.method.code.as_ref().expect("executable frame code")
    }
    fn invalid(&self, reason: &str) -> Error {
        self.invalid_at(self.pc, reason)
    }
    fn invalid_at(&self, pc: usize, reason: &str) -> Error {
        Error::InvalidJavaBytecode {
            class: self.class.to_string(),
            method: self.method.name.clone(),
            descriptor: self.method.descriptor.clone(),
            pc,
            reason: reason.into(),
        }
    }
    fn unit(&self, offset: usize) -> Result<u16, Error> {
        self.pc
            .checked_add(offset)
            .and_then(|pc| self.code().units.get(pc))
            .copied()
            .ok_or_else(|| self.invalid("truncated instruction or fallthrough past method end"))
    }
    fn get(&self, index: usize) -> Result<Register, Error> {
        match self.registers.get(index) {
            None => Err(self.invalid("register index out of bounds")),
            Some(Register::Uninitialized) => Err(self.invalid("read of uninitialized register")),
            Some(value) => Ok(*value),
        }
    }
    fn set(&mut self, index: usize, value: Register) -> Result<(), Error> {
        if index >= self.registers.len() {
            return Err(self.invalid("register index out of bounds"));
        }
        self.registers[index] = value;
        Ok(())
    }
    fn arithmetic(&mut self, instruction: u16) -> Result<Arithmetic, Error> {
        match instruction as u8 {
            0x2d..=0x30 | 0x7f..=0x80 | 0x82..=0x83 | 0x85..=0x8c | 0xa6..=0xaf | 0xc6..=0xcf => {
                self.float_op(instruction).map(Arithmetic::Advance)
            }
            0x31 | 0x7d | 0x7e | 0x81 | 0x84 | 0x9b..=0xa5 | 0xbb..=0xc5 => {
                self.long_op(instruction)
            }
            _ => self.int_op(instruction),
        }
    }
    fn word(&self, index: usize) -> Result<u32, Error> {
        match self.get(index)? {
            Register::Word(bits) => Ok(bits),
            _ => Err(self.invalid("expected a single word register")),
        }
    }
    fn wide(&self, index: usize) -> Result<u64, Error> {
        if let (Register::Word(low), Register::Word(high)) =
            (self.get(index)?, self.get(index + 1)?)
        {
            Ok(u64::from(low) | u64::from(high) << 32)
        } else {
            Err(self.invalid("non-word wide register pair"))
        }
    }
    fn set_wide(&mut self, index: usize, value: u64) -> Result<(), Error> {
        if index + 1 >= self.registers.len() {
            return Err(self.invalid("wide register pair out of bounds"));
        }
        self.set(index, Register::Word(value as u32))?;
        self.set(index + 1, Register::Word((value >> 32) as u32))
    }
    #[cfg(test)]
    fn static_target(&self, instruction: u16) -> Result<droidvm_apk::dex::MemberReference, Error> {
        self.invocation_target(instruction, true)
            .map(|(target, _)| target)
    }
    fn invocation_target(
        &self,
        instruction: u16,
        is_static: bool,
    ) -> Result<(droidvm_apk::dex::MemberReference, Vec<usize>), Error> {
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("missing caller DEX source"))?;
        let index = self.unit(1)?;
        let packed = self.unit(2)?;
        let registers = if matches!(instruction as u8, 0x6e..=0x72) {
            let count = usize::from(instruction >> 12);
            if count > 5 {
                return Err(self.invalid("invocation argument count exceeds 35c format"));
            }
            let all = [
                packed & 15,
                (packed >> 4) & 15,
                (packed >> 8) & 15,
                packed >> 12,
                (instruction >> 8) & 15,
            ];
            all[..count]
                .iter()
                .map(|value| usize::from(*value))
                .collect::<Vec<_>>()
        } else {
            let count = usize::from(instruction >> 8);
            let start = usize::from(packed);
            (start..start + count).collect::<Vec<_>>()
        };
        if registers.len() > usize::from(self.code().outgoing) {
            return Err(self.invalid("invocation exceeds outgoing register window"));
        }
        let target = source
            .dex()?
            .method_reference(usize::from(index))
            .map_err(|_| self.invalid("method reference index or metadata is invalid"))?;
        let descriptor = super::Descriptor::parse(&target.descriptor)
            .map_err(|_| self.invalid("invalid invocation descriptor"))?;
        if descriptor.parameter_units + usize::from(!is_static) != registers.len() {
            return Err(self.invalid("invocation argument word count differs from descriptor"));
        }
        let mut cursor = usize::from(!is_static);
        if !is_static
            && !matches!(
                self.get(registers[0])?,
                Register::Reference(_) | Register::Word(0)
            )
        {
            return Err(self.invalid("invocation receiver is not a reference"));
        }
        for parameter in descriptor.parameters {
            let register = registers[cursor];
            match parameter {
                super::Type::Primitive(b'J' | b'D') => {
                    if registers[cursor + 1] != register + 1 {
                        return Err(
                            self.invalid("wide invocation arguments require consecutive registers")
                        );
                    }
                    self.wide(register)?;
                    cursor += 2;
                }
                super::Type::Primitive(_) => {
                    if !matches!(self.get(register)?, Register::Word(_)) {
                        return Err(self.invalid("primitive invocation argument is not a word"));
                    }
                    cursor += 1;
                }
                _ => {
                    if !matches!(
                        self.get(register)?,
                        Register::Reference(_) | Register::Word(0)
                    ) {
                        return Err(self.invalid("object invocation argument is not a reference"));
                    }
                    cursor += 1;
                }
            }
        }
        Ok((target, registers))
    }
    fn allocate_instance(
        &mut self,
        engine: &mut crate::Engine,
        destination: usize,
    ) -> Result<(), Error> {
        if destination >= self.registers.len() {
            return Err(self.invalid("new-instance destination out of bounds"));
        }
        let index = self.unit(1)?;
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("new-instance caller DEX source unavailable"))?;
        let descriptor = source
            .dex()?
            .type_descriptor(usize::from(index))
            .map_err(|_| self.invalid("invalid new-instance type reference"))?;
        let object = super::instances::allocate(engine, &self.class, &descriptor)?;
        self.set(destination, Register::Reference(object))
    }
    fn array_or_instance(
        &mut self,
        engine: &mut crate::Engine,
        instruction: u16,
        layout: &branches::Layout,
    ) -> Result<usize, Error> {
        let a = usize::from(instruction >> 8);
        let opcode = instruction as u8;
        match opcode {
            0x21 | 0x23 => self.array_operation(engine, instruction)?,
            0x22 => self.allocate_instance(engine, a)?,
            0x24 | 0x25 => self.filled_new_array(engine, instruction)?,
            0x26 => self.fill_array(engine, a, layout)?,
            0x46 | 0x4d => self.reference_element(engine, instruction)?,
            0x44..=0x51 => self.primitive_element(engine, instruction)?,
            _ => return Err(self.unsupported(opcode)),
        }
        Ok(match opcode {
            0x21 => 1,
            0x24..=0x26 => 3,
            _ => 2,
        })
    }
    fn fill_array(
        &self,
        engine: &mut crate::Engine,
        register: usize,
        layout: &branches::Layout,
    ) -> Result<(), Error> {
        let reference = match self.get(register)? {
            Register::Reference(id) => id,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("fill-array-data register is not a reference")),
        };
        let payload = layout
            .array_payload(&self.code().units, self.pc)
            .map_err(|(pc, reason)| self.invalid_at(pc, reason))?;
        super::arrays::fill(
            engine,
            reference,
            payload.width,
            payload.count,
            payload.data,
        )
    }

    fn reference_element(
        &mut self,
        engine: &mut crate::Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let register = usize::from(instruction >> 8);
        if register >= self.registers.len() {
            return Err(self.invalid("reference array value register out of bounds"));
        }
        let operands = self.unit(1)?;
        let array = match self.get(usize::from(operands & 255))? {
            Register::Reference(id) => id,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("array operand is not a reference")),
        };
        let Register::Word(index) = self.get(usize::from(operands >> 8))? else {
            return Err(self.invalid("array index is not a word"));
        };
        if instruction as u8 == 0x46 {
            let value = super::arrays::get_reference(engine, array, index as i32)?;
            self.set(register, Register::Reference(value))
        } else {
            let value = match self.get(register)? {
                Register::Reference(id) => id,
                Register::Word(0) => 0,
                _ => return Err(self.invalid("array store value is not a reference")),
            };
            super::arrays::put_reference(engine, array, index as i32, value)
        }
    }
    fn array_operation(
        &mut self,
        engine: &mut crate::Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let packed = usize::from(instruction >> 8);
        let destination = packed & 15;
        if destination >= self.registers.len() {
            return Err(self.invalid("array destination out of bounds"));
        }
        if instruction as u8 == 0x21 {
            let reference = match self.get(packed >> 4)? {
                Register::Reference(reference) => reference,
                Register::Word(0) => 0,
                _ => return Err(self.invalid("array-length operand is not a reference")),
            };
            let length = super::arrays::length(engine, reference)?;
            self.set(destination, Register::Word(length as u32))
        } else {
            let index = self.unit(1)?;
            let length = match self.get(packed >> 4)? {
                Register::Word(value) => value as i32,
                _ => return Err(self.invalid("new-array length is not a word")),
            };
            let source = self
                .source
                .as_deref()
                .ok_or_else(|| self.invalid("new-array caller DEX source unavailable"))?;
            let descriptor = source
                .dex()?
                .type_descriptor(usize::from(index))
                .map_err(|_| self.invalid("invalid new-array type reference"))?;
            let object = super::arrays::allocate(engine, &self.class, &descriptor, length)?;
            self.set(destination, Register::Reference(object))
        }
    }
    fn invoke(
        &mut self,
        instruction: u16,
        engine: Option<&mut crate::Engine>,
    ) -> Result<Option<Frame<'a>>, Error> {
        match (instruction as u8, engine) {
            (0x6e | 0x6f | 0x72 | 0x74 | 0x75 | 0x78, Some(vm)) => {
                self.invoke_virtual(vm, instruction)
            }
            (0x70 | 0x76, Some(vm)) => {
                let frame = self.invoke_direct(vm, instruction)?;
                if frame.is_none() {
                    self.pending_result = Some(Returned::Void);
                }
                Ok(frame)
            }
            (0x71 | 0x77, vm) if self.source.is_some() => self.invoke_static(instruction, vm),
            (opcode, _) => Err(self.unsupported(opcode)),
        }
    }

    fn invoke_static(
        &mut self,
        instruction: u16,
        engine: Option<&mut crate::Engine>,
    ) -> Result<Option<Frame<'a>>, Error> {
        let (target, registers) = self.invocation_target(instruction, true)?;
        let Some(engine) = engine else {
            return Err(Error::JavaInvocationUnavailable {
                caller: format!(
                    "{}->{}{}",
                    self.class, self.method.name, self.method.descriptor
                ),
                pc: self.pc,
                class: target.owner,
                method: target.name,
                descriptor: target.descriptor,
            });
        };
        let arguments = registers
            .into_iter()
            .map(|register| self.get(register))
            .collect::<Result<Vec<_>, _>>()?;
        let owner = super::linking::static_method(engine, &self.class, &target)?;
        super::classes::initialize_engine(engine, &owner, engine.current_tid)?;
        let definition = std::sync::Arc::clone(&engine.java_methods.classes[&owner].definition);
        let source = engine.java_methods.classes[&owner].source.clone();
        let index = definition
            .methods
            .iter()
            .position(|method| method.name == target.name && method.descriptor == target.descriptor)
            .ok_or_else(|| self.invalid("linked method disappeared"))?;
        if owner == "android/os/SystemProperties" {
            if let Some(result) =
                system_properties::invoke(engine, &definition.methods[index], &arguments)?
            {
                self.pending_result = Some(result);
                return Ok(None);
            }
        }
        // This overload is caller-sensitive. Preserve the actual DEX frame.
        if owner == "java/lang/Class"
            && target.name == "forName"
            && target.descriptor == super::class_queries::FOR_NAME
        {
            let name = match arguments.as_slice() {
                [Register::Reference(id)] => *id,
                [Register::Word(0)] => 0,
                _ => return Err(self.invalid("Class.forName expects a String")),
            };
            let mirror = super::class_queries::for_name(engine, &self.class, name)?;
            self.pending_result = Some(Returned::Reference(mirror));
            return Ok(None);
        }
        if let Some(result) =
            jni_static::bootstrap(engine, &owner, &definition.methods[index], &arguments)?
        {
            self.pending_result = Some(result);
            return Ok(None);
        }
        prepare_static(
            Cow::Owned(owner),
            MethodRef::Loaded(definition, index),
            source.map(SourceRef::Loaded),
            &arguments,
            Some(engine),
        )
        .map(Some)
    }

    fn invoke_direct(
        &mut self,
        engine: &mut crate::Engine,
        instruction: u16,
    ) -> Result<Option<Frame<'a>>, Error> {
        let (target, registers) = self.invocation_target(instruction, false)?;
        let receiver = match self.get(registers[0])? {
            Register::Reference(reference) => reference,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("constructor receiver is not a reference")),
        };
        if target.name != "<init>" {
            let owner = super::linking::direct_method(engine, &self.class, &target, receiver)?;
            let arguments = registers
                .into_iter()
                .map(|register| self.get(register))
                .collect::<Result<Vec<_>, _>>()?;
            let class = &engine.java_methods.classes[&owner];
            let definition = Arc::clone(&class.definition);
            let source = class.source.clone();
            let index = definition
                .methods
                .iter()
                .position(|method| {
                    method.name == target.name && method.descriptor == target.descriptor
                })
                .ok_or_else(|| self.invalid("linked direct method disappeared"))?;
            return prepare_frame(
                Cow::Owned(owner),
                MethodRef::Loaded(definition, index),
                source.map(SourceRef::Loaded),
                &arguments,
                Some(engine),
                false,
            )
            .map(Some);
        }
        let owner = super::classes::name(&target.owner)?;
        if owner == "java/lang/String" {
            if !engine.strings.pending_construction.remove(&receiver) {
                return Err(self.invalid("String receiver is not pending construction"));
            }
            let result = registers[1..]
                .iter()
                .map(|r| self.get(*r))
                .collect::<Result<Vec<_>, _>>()
                .and_then(|args| jni_new::construct_string(engine, &target.descriptor, &args));
            engine.strings.discard_unpublished_name(receiver);
            let id = result?;
            self.replace_string_aliases(receiver, id);
            return Ok(None);
        }

        if !super::bootstrap::owns(&owner)
            || owner == "java/lang/Enum"
            || owner == super::bootstrap::sqlite_open_helper::OWNER
            || self
                .constructor
                .is_some_and(|current| current.id == receiver)
        {
            let arguments = registers
                .into_iter()
                .map(|register| self.get(register))
                .collect::<Result<Vec<_>, _>>()?;
            return managed_constructor::prepare(engine, Some(self), &target, &arguments);
        }
        if owner == "java/lang/Object"
            && target.descriptor == "()V"
            && engine
                .java_instances
                .values
                .get(&receiver)
                .is_some_and(|v| v.class != owner)
        {
            managed_constructor::initialize_object(engine, receiver)?;
            return Ok(None);
        }
        if owner == super::constructors::throwable::ILLEGAL_STATE
            && matches!(target.descriptor.as_str(), "()V" | "(Ljava/lang/String;)V")
        {
            let message = match registers.get(1).map(|r| self.get(*r)).transpose()? {
                None | Some(Register::Word(0)) => 0,
                Some(Register::Reference(id)) => id,
                _ => return Err(self.invalid("exception expects a String")),
            };
            super::constructors::throwable::illegal_state(engine, receiver, message)?;
            return Ok(None);
        }
        let constructed =
            self.bootstrap_constructor(engine, &target, &owner, receiver, &registers)?;
        if constructed {
            return Ok(None);
        }
        Err(Error::JavaInvocationUnavailable {
            caller: format!(
                "{}->{}{}",
                self.class, self.method.name, self.method.descriptor
            ),
            pc: self.pc,
            class: target.owner,
            method: target.name,
            descriptor: target.descriptor,
        })
    }
    fn replace_string_aliases(&mut self, old: u64, new: u64) {
        for register in &mut self.registers {
            if *register == Register::Reference(old) {
                *register = Register::Reference(new);
            }
        }
    }
    fn specialized_constructor(
        &self,
        engine: &mut crate::Engine,
        target: &droidvm_apk::dex::MemberReference,
        owner: &str,
        receiver: u64,
        registers: &[usize],
    ) -> Result<bool, Error> {
        if owner == "android/os/Bundle" && target.descriptor == "()V" {
            super::bootstrap::bundle::construct_bundle(engine, Some(receiver))?;
            return Ok(true);
        }
        if owner == super::bootstrap::binder::OWNER
            && matches!(target.descriptor.as_str(), "()V" | "(Ljava/lang/String;)V")
        {
            let descriptor = match registers.get(1).map(|r| self.get(*r)).transpose()? {
                None | Some(Register::Word(0)) => 0,
                Some(Register::Reference(id)) => id,
                _ => return Err(self.invalid("Binder descriptor must be a String")),
            };
            engine.construct_local_binder(Some(receiver), descriptor)?;
            return Ok(true);
        }
        if target.name == "<init>"
            && super::bootstrap::providers::resolve(
                engine,
                owner,
                &target.name,
                &target.descriptor,
                false,
            )?
            .is_some()
        {
            let args = registers[1..]
                .iter()
                .map(|i| self.get(*i))
                .collect::<Result<Vec<_>, _>>()?;
            super::bootstrap::providers::construct(engine, owner, Some(receiver), &args)?;
            return Ok(true);
        }
        if super::bootstrap::date_format::declared(engine, owner, &target.name, &target.descriptor)?
            && target.name == "<init>"
        {
            let args = registers[1..]
                .iter()
                .map(|i| self.get(*i))
                .collect::<Result<Vec<_>, _>>()?;
            super::bootstrap::date_format::constructor(
                engine,
                Some(receiver),
                owner,
                &target.descriptor,
                &args,
            )?;
            return Ok(true);
        }
        if owner == super::bootstrap::random::OWNER
            && super::bootstrap::random::declared(engine, owner, &target.name, &target.descriptor)?
        {
            let args = registers[1..]
                .iter()
                .map(|i| self.get(*i))
                .collect::<Result<Vec<_>, _>>()?;
            super::bootstrap::random::constructor(
                engine,
                Some(receiver),
                &target.descriptor,
                &args,
            )?;
            return Ok(true);
        }
        Ok(false)
    }
    fn single_reference_constructor(owner: &str, signature: &str) -> bool {
        use super::constructors::path_element;
        matches!(
            (owner, signature),
            (
                "android/content/ContextWrapper",
                "(Landroid/content/Context;)V"
            ) | (
                "java/io/FileInputStream" | "java/io/FileOutputStream",
                "(Ljava/io/FileDescriptor;)V"
            ) | ("java/io/FilterOutputStream", "(Ljava/io/OutputStream;)V")
                | ("android/os/Handler", "(Landroid/os/Looper;)V")
                | ("java/lang/ref/WeakReference", "(Ljava/lang/Object;)V")
                | ("java/lang/Thread", "(Ljava/lang/Runnable;)V")
                | ("java/io/InputStreamReader", "(Ljava/io/InputStream;)V")
                | ("java/io/BufferedReader", "(Ljava/io/Reader;)V")
                | (
                    "java/util/ArrayList" | "java/util/LinkedHashSet" | super::json_array::OWNER,
                    "(Ljava/util/Collection;)V"
                )
                | ("java/util/Properties", "(Ljava/util/Properties;)V")
                | (
                    path_element::RESOURCE | path_element::NATIVE,
                    "(Ljava/io/File;)V"
                )
        )
    }

    fn bootstrap_constructor(
        &self,
        engine: &mut crate::Engine,
        target: &droidvm_apk::dex::MemberReference,
        owner: &str,
        receiver: u64,
        registers: &[usize],
    ) -> Result<bool, Error> {
        use super::{bootstrap::reentrant_lock, constructors::path_element};
        let arguments = || {
            registers[1..]
                .iter()
                .map(|i| self.get(*i))
                .collect::<Result<Vec<_>, _>>()
        };
        if native_virtual::explicit_intent::matches(owner, &target.descriptor) {
            let args = arguments()?;
            native_virtual::explicit_intent::initialize(
                engine,
                owner,
                &target.descriptor,
                receiver,
                &args,
            )?;
            return Ok(true);
        }
        if self.specialized_constructor(engine, target, owner, receiver, registers)? {
            return Ok(true);
        }
        if owner == reentrant_lock::LOCK
            && reentrant_lock::declared(engine, owner, &target.name, &target.descriptor, false)?
        {
            reentrant_lock::constructor(engine, Some(receiver), &[])?;
            return Ok(true);
        }
        if owner == "java/io/File"
            && super::file::child_constructor(&target.descriptor)
            && super::file::declared(engine, owner, &target.name, &target.descriptor)?
        {
            let reference = |r| match self.get(r)? {
                Register::Reference(id) => Ok(id),
                Register::Word(0) => Ok(0),
                _ => Err(self.invalid("expected File constructor reference")),
            };
            super::file::initialize_pair(
                engine,
                receiver,
                &target.descriptor,
                reference(registers[1])?,
                reference(registers[2])?,
            )?;
            return Ok(true);
        }
        if path_element::specialized(owner, &target.descriptor) {
            let args = arguments()?;
            jni_new::path_element(&target.descriptor, engine, Some(receiver), &args)?;
            return Ok(true);
        }
        if let Some(spec) = super::constructors::filter_streams::spec(owner) {
            let args = arguments()?;
            let (input, options) =
                jni_new::filter_arguments(engine, &spec, &target.descriptor, &args)?;
            super::constructors::filter_streams::initialize(
                engine, receiver, &spec, input, options,
            )?;
            return Ok(true);
        }
        Ok(match target.descriptor.as_str() {
            signature if Self::single_reference_constructor(owner, signature) => {
                let arg =
                    jni_new::bootstrap_argument(&target.descriptor, &[self.get(registers[1])?])?;
                managed_constructor::invoke_reference(engine, target, receiver, arg)?
            }
            "(Ljava/lang/String;)V"
                if matches!(
                    owner,
                    super::builder::OWNER
                        | super::json_array::OWNER
                        | super::bootstrap::intent_filter::OWNER
                        | "java/io/FileInputStream"
                ) || super::file::declared(engine, owner, &target.name, &target.descriptor)? =>
            {
                let input = match self.get(registers[1])? {
                    Register::Reference(id) => id,
                    Register::Word(0) => 0,
                    _ => return Err(self.invalid("constructor expects a String")),
                };
                super::constructors::string_argument(engine, owner, receiver, input)?;
                true
            }
            "(Z)V" => {
                let boolean = match self.get(registers[1])? {
                    Register::Word(0) => false,
                    Register::Word(1) => true,
                    _ => return Err(self.invalid("constructor boolean argument outside 0..=1")),
                };
                super::constructors::invoke_with_boolean(engine, target, receiver, Some(boolean))?
            }
            "(I)V" => {
                let Register::Word(word) = self.get(registers[1])? else {
                    return Err(self.invalid("constructor int argument is not a word"));
                };
                super::constructors::invoke_with_int(engine, target, receiver, word as i32)?
            }
            _ => super::constructors::invoke(engine, target, receiver)?,
        })
    }
    fn static_field(&mut self, engine: &mut crate::Engine, instruction: u16) -> Result<(), Error> {
        use super::fields::Operand;
        let opcode = instruction as u8;
        let register = usize::from(instruction >> 8);
        if register >= self.registers.len()
            || ((opcode - 0x60) % 7 == 1 && register + 1 >= self.registers.len())
        {
            return Err(self.invalid("static field register out of bounds"));
        }
        let index = self.unit(1)?;
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("field caller DEX source unavailable"))?;
        let target = source
            .dex()?
            .field_reference(usize::from(index))
            .map_err(|_| self.invalid("invalid field reference"))?;
        let kind = (opcode - 0x60) % 7;
        if opcode >= 0x67 {
            let value = match kind {
                1 => Operand::Wide(self.wide(register)?),
                2 => match self.get(register)? {
                    Register::Reference(reference) => Operand::Reference(reference),
                    Register::Word(0) => Operand::Reference(0),
                    _ => return Err(self.invalid("static object field requires reference")),
                },
                _ => match self.get(register)? {
                    Register::Word(value) => Operand::Word(value),
                    _ => return Err(self.invalid("static scalar field requires word")),
                },
            };
            super::fields::write(engine, &self.class, &self.method.name, &target, kind, value)
        } else {
            match super::fields::read(engine, &self.class, &target, kind)? {
                Operand::Word(value) => self.set(register, Register::Word(value)),
                Operand::Wide(value) => self.set_wide(register, value),
                Operand::Reference(value) => self.set(register, Register::Reference(value)),
            }
        }
    }
    fn constant(&mut self, instruction: u16) -> Result<usize, Error> {
        let opcode = instruction as u8;
        let a = usize::from(instruction >> 8);
        let width = match opcode {
            0x12 => {
                let value = i32::from((instruction as i16) >> 12) as u32;
                self.set(a & 15, Register::Word(value))?;
                1
            }
            0x13..=0x15 => {
                let low = self.unit(1)?;
                let (value, width) = match opcode {
                    0x13 => (i32::from(low as i16) as u32, 2),
                    0x14 => (u32::from(low) | u32::from(self.unit(2)?) << 16, 3),
                    _ => (u32::from(low) << 16, 2),
                };
                self.set(a, Register::Word(value))?;
                width
            }
            0x16..=0x19 => {
                let low = self.unit(1)?;
                let (value, width) = match opcode {
                    0x16 => (i64::from(low as i16) as u64, 2),
                    0x17 => (
                        i64::from((u32::from(low) | u32::from(self.unit(2)?) << 16) as i32) as u64,
                        3,
                    ),
                    0x18 => (
                        u64::from(low)
                            | u64::from(self.unit(2)?) << 16
                            | u64::from(self.unit(3)?) << 32
                            | u64::from(self.unit(4)?) << 48,
                        5,
                    ),
                    _ => (u64::from(low) << 48, 2),
                };
                self.set_wide(a, value)?;
                width
            }
            _ => return Err(self.unsupported(opcode)),
        };
        Ok(width)
    }
    fn unsupported(&self, opcode: u8) -> Error {
        Error::UnsupportedJavaBytecode {
            class: self.class.to_string(),
            method: self.method.name.clone(),
            descriptor: self.method.descriptor.clone(),
            pc: self.pc,
            opcode,
        }
    }
    #[cfg(test)]
    fn run(&mut self) -> Result<(), Error> {
        self.run_with_engine(None).map(|_| ())
    }
    fn run_with_engine(
        &mut self,
        mut engine: Option<&mut crate::Engine>,
    ) -> Result<Returned, Error> {
        let mut frames: Vec<Frame<'a>> = Vec::new();
        let mut locks = super::monitor::DexLocks::default();
        let base = engine.as_ref().map_or(0, |vm| vm.java_methods.frames.len());
        let result = (|| loop {
            let depth = frames.len();
            let active = if let Some(frame) = frames.last_mut() {
                frame
            } else {
                &mut *self
            };
            if let Some(vm) = engine.as_deref_mut() {
                let stack = &mut vm.java_methods.frames;
                if stack.len() == base + depth {
                    stack.push((
                        super::Key {
                            class: active.class.to_string(),
                            name: active.method.name.clone(),
                            descriptor: active.method.descriptor.clone(),
                            is_static: active.method.access_flags & 8 != 0,
                        },
                        active.pc,
                    ));
                }
            }
            // Nested class initialization runs its own interpreter. A guest
            // exception from it belongs to the instruction still at this PC.
            let outcome = match active.resume(engine.as_deref_mut(), &mut locks, depth) {
                Err(Error::UncaughtJavaException { object }) => Outcome::Thrown(object),
                other => other?,
            };
            match outcome {
                Outcome::Call(frame) => {
                    let vm = engine
                        .as_deref_mut()
                        .ok_or_else(|| self.invalid("static call requires VM"))?;
                    if vm.java_methods.execution_depth >= 128 {
                        return Err(Error::InvalidJavaMethod("DEX call depth exceeded".into()));
                    }
                    vm.java_methods.execution_depth += 1;
                    frame.begin_constructor(vm);
                    frames.push(frame);
                }
                Outcome::Thrown(object) => {
                    let vm = engine
                        .as_deref_mut()
                        .ok_or_else(|| self.invalid("throw requires VM"))?;
                    loop {
                        let frame = frames.last_mut().unwrap_or(self);
                        if frame.catch(vm, object)? {
                            break;
                        }
                        frame.abort_constructor(vm);
                        locks.check_leave(frames.len())?;
                        if frames.pop().is_none() {
                            return Err(Error::UncaughtJavaException { object });
                        }
                        vm.java_methods.frames.pop();
                        vm.java_methods.execution_depth -= 1;
                    }
                }
                Outcome::Returned(value) => {
                    locks.check_leave(depth)?;
                    if let Some(vm) = engine.as_deref_mut() {
                        active.finish_constructor(vm)?;
                    }
                    if frames.pop().is_none() {
                        return Ok(value);
                    }
                    let methods = &mut engine.as_deref_mut().unwrap().java_methods;
                    methods.frames.pop();
                    methods.execution_depth -= 1;
                    let parent = if let Some(frame) = frames.last_mut() {
                        frame
                    } else {
                        &mut *self
                    };
                    // Retain the invoke PC while its callee runs. A propagated
                    // exception belongs to that instruction's protected range.
                    parent.pc += 3;
                    parent.pending_result = Some(value);
                }
            }
        })();
        if let Some(engine) = engine {
            if result.is_err() {
                // Keep the innermost failure across nested class initializer
                // unwinding. Never capture register contents or arguments.
                #[cfg(test)]
                if engine.java_methods.failed_frames.is_empty() {
                    engine.java_methods.failed_frames = engine.java_methods.frames.clone();
                }
                for frame in frames.iter().chain(std::iter::once(&*self)) {
                    frame.abort_constructor(engine);
                }
            }
            engine.java_methods.frames.truncate(base);
            engine.java_methods.execution_depth -= frames.len();
            return result.map_err(|error| locks.unwind(engine, error));
        }
        result
    }
    fn move_register(&mut self, instruction: u16) -> Result<usize, Error> {
        let opcode = instruction as u8;
        let a = usize::from(instruction >> 8);
        let kind = (opcode - 1) / 3;
        let (destination, source, width) = match (opcode - 1) % 3 {
            0 => (a & 15, a >> 4, 1),
            1 => (a, usize::from(self.unit(1)?), 2),
            _ => {
                if a != 0 {
                    return Err(self.invalid("reserved move/16 bits"));
                }
                (usize::from(self.unit(1)?), usize::from(self.unit(2)?), 3)
            }
        };
        if kind == 1 {
            // Read both halves before writing, including overlapping pairs.
            let value = self.wide(source)?;
            self.set_wide(destination, value)?;
        } else {
            let value = self.get(source)?;
            let value = match (kind, value) {
                (0, Register::Word(_)) | (2, Register::Reference(_)) => value,
                (2, Register::Word(0)) => Register::Reference(0),
                _ => return Err(self.invalid("move register kind mismatch")),
            };
            self.set(destination, value)?;
        }
        Ok(width)
    }
    fn charge_step(
        &self,
        engine: Option<&mut crate::Engine>,
        local_steps: &mut usize,
    ) -> Result<(), Error> {
        *local_steps += 1;
        if let Some(engine) = engine {
            let (_, pc) = engine
                .java_methods
                .frames
                .last_mut()
                .ok_or_else(|| self.invalid("missing active DEX frame"))?;
            *pc = self.pc;
            engine.java_methods.execution_steps += 1;
            if engine.java_methods.execution_steps > 100_000 {
                return Err(self.invalid("shared DEX instruction budget exceeded"));
            }
        } else if *local_steps > 100_000 {
            return Err(self.invalid("DEX instruction budget exceeded"));
        }
        Ok(())
    }
    fn validated_layout(&self) -> Result<branches::Layout, Error> {
        let layout = branches::Layout::decode(&self.code().units)
            .map_err(|(pc, reason)| self.invalid_at(pc, reason))?;
        handler_layout::validate(self.code(), &layout)
            .map_err(|(pc, reason)| self.invalid_at(pc, reason))?;
        Ok(layout)
    }

    fn monitor_op(
        &self,
        vm: &mut crate::Engine,
        locks: &mut super::monitor::DexLocks,
        depth: usize,
        instruction: u16,
    ) -> Result<(), Error> {
        let object = match self.get(usize::from(instruction >> 8))? {
            Register::Reference(id) if id != 0 => id,
            Register::Reference(0) | Register::Word(0) => {
                return Err(Error::JavaLinkingUnavailable(
                    "null monitor needs a VM NullPointerException".into(),
                ))
            }
            _ => return Err(self.invalid("monitor requires reference")),
        };
        if instruction as u8 == 0x1d {
            locks.acquire(vm, depth, object)
        } else {
            locks.release(vm, depth, object)
        }
    }

    fn resume(
        &mut self,
        mut engine: Option<&mut crate::Engine>,
        locks: &mut super::monitor::DexLocks,
        depth: usize,
    ) -> Result<Outcome<'a>, Error> {
        let layout = self.validated_layout()?;
        let mut local_steps = 0;
        loop {
            if !layout.is_instruction(self.pc) {
                return Err(self.invalid("execution entered payload, operand, or past method end"));
            }
            self.charge_step(engine.as_deref_mut(), &mut local_steps)?;
            let instruction = self.unit(0)?;
            let opcode = instruction as u8;
            let a = usize::from(instruction >> 8);
            if !matches!(opcode, 0x0a..=0x0c) {
                self.pending_result = None;
            }
            let width = match opcode {
                0x0a..=0x0c => {
                    self.move_result(opcode, a)?;
                    1
                }
                0x0d => return Err(self.invalid("move-exception without an exception")),
                0x27 if engine.is_some() => {
                    return self
                        .exception_operand(engine.as_deref_mut().unwrap(), a)
                        .map(Outcome::Thrown)
                }
                0x0e..=0x11 => {
                    return self
                        .returned(opcode, a, engine.as_deref_mut())
                        .map(Outcome::Returned)
                }
                0x00 => {
                    if a != 0 {
                        return Err(
                            self.invalid("reserved instruction bits or payload on execution path")
                        );
                    }
                    1
                }
                0x01..=0x09 => self.move_register(instruction)?,
                0x28..=0x2c | 0x32..=0x3d => {
                    self.pc = self.branch(instruction, &layout)?;
                    continue;
                }
                0x12..=0x19 => self.constant(instruction)?,
                0x2d..=0x31 | 0x7b..=0xe2 => {
                    let result = self.arithmetic(instruction)?;
                    match result {
                        Arithmetic::Advance(width) => width,
                        Arithmetic::DivideByZero => {
                            let vm = engine.as_deref_mut().ok_or_else(|| {
                                Error::JavaLinkingUnavailable(
                                    "division by zero needs a VM ArithmeticException".into(),
                                )
                            })?;
                            return super::constructors::throwable::divide_by_zero(vm)
                                .map(Outcome::Thrown);
                        }
                    }
                }
                0x1a | 0x1b if engine.is_some() => {
                    self.string_literal(engine.as_deref_mut().unwrap(), instruction)?
                }
                0x1c if engine.is_some() => {
                    self.class_constant(engine.as_deref_mut().unwrap(), instruction)?;
                    2
                }
                0x1d | 0x1e if engine.is_some() => {
                    self.monitor_op(engine.as_deref_mut().unwrap(), locks, depth, instruction)?;
                    1
                }
                0x1f | 0x20 if engine.is_some() => {
                    self.type_check(engine.as_deref_mut().unwrap(), instruction)?;
                    2
                }
                0x21..=0x26 | 0x44..=0x51 if engine.is_some() => {
                    self.array_or_instance(engine.as_deref_mut().unwrap(), instruction, &layout)?
                }
                0x52..=0x5f if engine.is_some() => {
                    self.instance_field(engine.as_deref_mut().unwrap(), instruction)?;
                    2
                }
                0x60..=0x6d if engine.is_some() => {
                    self.static_field(engine.as_deref_mut().unwrap(), instruction)?;
                    2
                }
                0x6e..=0x72 | 0x74..=0x78 => {
                    if let Some(frame) = self.invoke(instruction, engine.as_deref_mut())? {
                        return Ok(Outcome::Call(frame));
                    }
                    3
                }
                _ => return Err(self.unsupported(opcode)),
            };
            self.pc += width;
        }
    }
}

#[cfg(test)]
pub(super) fn execute_initializer(class: &str, method: &Method) -> Result<(), Error> {
    execute_with_source(class, method, None, None)
}

pub(super) fn execute_with_source(
    class: &str,
    method: &Method,
    source: Option<&super::source::Source>,
    engine: Option<&mut crate::Engine>,
) -> Result<(), Error> {
    if method.name != "<clinit>" || method.descriptor != "()V" || method.access_flags & 8 == 0 {
        return Err(Error::InvalidJavaMethod(
            "invalid class initializer declaration".into(),
        ));
    }
    execute_static(class, method, source, &[], engine).map(|_| ())
}

fn execute_static(
    class: &str,
    method: &Method,
    source: Option<&super::source::Source>,
    arguments: &[Register],
    mut engine: Option<&mut crate::Engine>,
) -> Result<Returned, Error> {
    let frame = prepare_static(
        Cow::Borrowed(class),
        MethodRef::Borrowed(method),
        source.map(SourceRef::Borrowed),
        arguments,
        engine.as_deref_mut(),
    )?;
    execute_entry(frame, engine)
}

// Only fall back to Object when no modeled class in the chain overrides
// the requested operation. Keep explicit implementations on their own paths.
fn bootstrap_object_default(e: &crate::Engine, id: u64, text: bool) -> Result<bool, Error> {
    let Some(instance) = e.java_instances.values.get(&id) else {
        return Ok(false);
    };
    let mut owner = instance.class.clone();
    for _ in 0..128 {
        if owner == "java/lang/Object" {
            super::bootstrap::validate_object(e)?;
            return Ok(true);
        }
        let Some(class) = e.java_methods.classes.get(&owner) else {
            return Ok(false);
        };
        if class.source.is_some()
            || class.bootstrap_shape.is_none()
            || class.definition.methods.iter().any(|m| {
                (m.name == "hashCode" && m.descriptor == "()I")
                    || (text && m.name == "toString" && m.descriptor == "()Ljava/lang/String;")
            })
        {
            return Ok(false);
        }
        let Some(parent) = class.definition.parent.as_deref() else {
            return Ok(false);
        };
        owner = super::classes::name(parent)?;
    }
    Ok(false)
}

// String.valueOf(Object) can enter a public DEX override. Limit nested
// interpreter re-entry separately from the iterative guest call stack.
pub(super) fn object_text(engine: &mut crate::Engine, id: u64) -> Result<u64, Error> {
    let descriptor = super::assignability::reference_descriptor(engine, id)?;
    if descriptor == "Ljava/lang/Class;" {
        return super::class_queries::mirror_text(engine, id);
    }
    let unsupported = || {
        Error::JavaLinkingUnavailable(format!(
            "unresolved Object.toString implementation for {descriptor}"
        ))
    };
    let instance = engine
        .java_instances
        .values
        .get(&id)
        .ok_or_else(unsupported)?;
    let class = engine
        .java_methods
        .classes
        .get(&instance.class)
        .ok_or_else(unsupported)?;
    if class.source.is_none() {
        return if super::is_throwable(engine, id)? {
            super::constructors::throwable::to_string(engine, id)
        } else if bootstrap_object_default(engine, id, true)? {
            let name = engine.java_instances.values[&id].class.replace('/', ".");
            let hash = engine.managed_identity_hash(id)?;
            engine.new_string(&format!("{name}@{hash:x}"))
        } else {
            Err(unsupported())
        };
    }
    if !class.definition.methods.iter().any(|m| {
        m.name == "toString" && m.descriptor == "()Ljava/lang/String;" && m.access_flags & 9 == 1
    }) {
        return Err(unsupported());
    }
    if engine.java_methods.execution_depth >= 32 {
        return Err(Error::JavaLinkingUnavailable(
            "nested toString depth exceeded".into(),
        ));
    }
    let target = droidvm_apk::dex::MemberReference {
        // A public override may live on a private DEX class. String.valueOf
        // references the public Object method and invokes it virtually.
        owner: "Ljava/lang/Object;".into(),
        name: "toString".into(),
        descriptor: "()Ljava/lang/String;".into(),
    };
    let frame = native_virtual::managed(
        engine,
        "java/lang/String",
        &target,
        &[Register::Reference(id)],
        super::linking::Dispatch::Virtual,
    )?;
    match execute_entry(frame, Some(engine))? {
        Returned::Reference(text) if text == 0 || crate::strings::is_string(engine, text) => {
            Ok(text)
        }
        _ => Err(Error::InvalidJavaMethod(
            "toString did not return a String".into(),
        )),
    }
}

// A host-initiated static method runs through the ordinary DEX frame path.
// The caller supplies the resolved owner, declaration index and source; the
// frame type itself stays private to this module.
pub(in crate::java) fn host_static_invoke(
    engine: &mut crate::Engine,
    owner: String,
    index: usize,
    source: std::sync::Arc<super::source::Source>,
    arguments: &[Register],
) -> Result<Returned, Error> {
    let class = &engine.java_methods.classes[&owner];
    let frame = prepare_frame(
        Cow::Owned(owner),
        MethodRef::Loaded(class.definition.clone(), index),
        Some(SourceRef::Loaded(source)),
        arguments,
        Some(engine),
        true,
    )?;
    execute_entry(frame, Some(engine))
}

// A host-initiated instance method runs through the ordinary DEX frame path.
// Override selection is the guest's: `linking::virtual_method` walks the real
// class hierarchy of the receiver and applies the same access rules a guest
// `invoke-virtual` would, so the host cannot pick a declaration the guest could
// not reach. The frame type itself stays private to this module.
pub(in crate::java) fn host_instance_invoke(
    engine: &mut crate::Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    arguments: &[Register],
) -> Result<Returned, Error> {
    let frame = native_virtual::managed(
        engine,
        caller,
        target,
        arguments,
        super::linking::Dispatch::Virtual,
    )?;
    execute_entry(frame, Some(engine))
}

// ArrayList.java:188 dispatches to the source collection, including guest
// implementations. Use the same interface lookup and frame as invoke-interface.
pub(in crate::java) fn collection_array(e: &mut crate::Engine, source: u64) -> Result<u64, Error> {
    let target = droidvm_apk::dex::MemberReference {
        owner: "Ljava/util/Collection;".into(),
        name: "toArray".into(),
        descriptor: "()[Ljava/lang/Object;".into(),
    };
    let caller = "java/util/ArrayList";
    let args = [Register::Reference(source)];
    let result = if let Some(value) =
        native_virtual::modeled_collection_call(e, caller, &target, source, &args, true)?
    {
        value
    } else {
        let frame = native_virtual::managed(
            e,
            caller,
            &target,
            &args,
            super::linking::Dispatch::Interface,
        )?;
        execute_entry(frame, Some(e))?
    };
    match result {
        Returned::Reference(id) => Ok(id),
        _ => Err(Error::InvalidJavaMethod(
            "Collection.toArray must return an array".into(),
        )),
    }
}

// Reflection has already resolved the declaration and initialized its owner.
// Reuse the same checked static bodies as invoke-static and CallStatic*Method.
pub(in crate::java) fn reflected_invoke(
    engine: &mut crate::Engine,
    owner: String,
    index: usize,
    arguments: &[Register],
) -> Result<Returned, Error> {
    let class = &engine.java_methods.classes[&owner];
    let definition = class.definition.clone();
    let method = &definition.methods[index];
    let is_static = method.access_flags & 8 != 0;
    let Some(source) = class.source.clone() else {
        if is_static && class.bootstrap_shape.is_some() {
            if let Some(value) = jni_static::bootstrap(engine, &owner, method, arguments)? {
                return Ok(value);
            }
        }
        return Err(Error::JavaBytecodeExecutionUnavailable {
            class: owner,
            method: method.name.clone(),
            descriptor: method.descriptor.clone(),
        });
    };
    let frame = prepare_frame(
        Cow::Owned(owner),
        MethodRef::Loaded(definition, index),
        Some(SourceRef::Loaded(source)),
        arguments,
        Some(engine),
        is_static,
    )?;
    execute_entry(frame, Some(engine))
}

fn execute_entry(
    mut frame: Frame<'_>,
    mut engine: Option<&mut crate::Engine>,
) -> Result<Returned, Error> {
    if let Some(engine) = engine.as_deref_mut() {
        if engine.java_methods.execution_depth >= 128 {
            return Err(Error::InvalidJavaMethod("DEX call depth exceeded".into()));
        }
        if engine.java_methods.execution_depth == 0 {
            engine.java_methods.execution_steps = 0;
            #[cfg(test)]
            engine.java_methods.failed_frames.clear();
        }
        engine.java_methods.execution_depth += 1;
        frame.begin_constructor(engine);
    }
    let result = frame.run_with_engine(engine.as_deref_mut());
    if let Some(engine) = engine {
        engine.java_methods.execution_depth -= 1;
    }
    result
}
fn prepare_static<'a>(
    class: Cow<'a, str>,
    method: MethodRef<'a>,
    source: Option<SourceRef<'a>>,
    arguments: &[Register],
    engine: Option<&mut crate::Engine>,
) -> Result<Frame<'a>, Error> {
    prepare_frame(class, method, source, arguments, engine, true)
}
fn prepare_frame<'a>(
    class: Cow<'a, str>,
    method: MethodRef<'a>,
    source: Option<SourceRef<'a>>,
    arguments: &[Register],
    mut engine: Option<&mut crate::Engine>,
    is_static: bool,
) -> Result<Frame<'a>, Error> {
    let unavailable = || Error::JavaBytecodeExecutionUnavailable {
        class: class.to_string(),
        method: method.name.clone(),
        descriptor: method.descriptor.clone(),
    };
    let descriptor = super::Descriptor::parse(&method.descriptor)?;
    let code = method.code.as_ref().ok_or_else(unavailable)?;
    if (code.tries != 0) != code.exceptions.is_some()
        || (method.access_flags & 8 != 0) != is_static
        // DEX ACC_DECLARED_SYNCHRONIZED (0x20000) is reflection metadata.
        // Managed code takes its locks with monitor-enter/exit instructions.
        || method.access_flags & (0x100 | 0x400 | 0x20) != 0
    {
        return Err(unavailable());
    }
    let incoming = descriptor.parameter_units + usize::from(!is_static);
    if usize::from(code.incoming) != incoming
        || arguments.len() != incoming
        || code.incoming > code.registers
    {
        return Err(Error::InvalidJavaMethod(
            "method frame incoming window differs from descriptor".into(),
        ));
    }
    let mut cursor = 0;
    if !is_static {
        let Register::Reference(receiver) = arguments[0] else {
            return Err(Error::InvalidJavaMethod(
                "instance frame requires a non-null receiver".into(),
            ));
        };
        if receiver == 0 {
            return Err(Error::InvalidJavaObject(
                "null instance frame receiver".into(),
            ));
        }
        returns::check_reference(engine.as_deref_mut(), receiver, &format!("L{class};"))?;
        cursor = 1;
    }
    for parameter in &descriptor.parameters {
        match parameter {
            super::Type::Primitive(b'J' | b'D') => {
                if !matches!(
                    (arguments[cursor], arguments[cursor + 1]),
                    (Register::Word(_), Register::Word(_))
                ) {
                    return Err(Error::InvalidJavaMethod(
                        "wide parameter requires word pair".into(),
                    ));
                }
                cursor += 2;
            }
            super::Type::Primitive(_) => {
                if !matches!(arguments[cursor], Register::Word(_)) {
                    return Err(Error::InvalidJavaMethod(
                        "primitive parameter requires word".into(),
                    ));
                }
                cursor += 1;
            }
            super::Type::Object(_) | super::Type::Array(_, _) => {
                let reference = match arguments[cursor] {
                    Register::Reference(r) => r,
                    Register::Word(0) => 0,
                    _ => {
                        return Err(Error::InvalidJavaMethod(
                            "reference parameter requires reference".into(),
                        ))
                    }
                };
                let target = type_descriptor(parameter);
                returns::check_reference(engine.as_deref_mut(), reference, &target)?;
                cursor += 1;
            }
        }
    }
    let mut registers = vec![Register::Uninitialized; usize::from(code.registers)];
    let start = registers.len() - arguments.len();
    registers[start..].copy_from_slice(arguments);
    Ok(Frame {
        class,
        method,
        source,
        registers,
        pc: 0,
        pending_result: None,
        constructor: None,
    })
}

pub(in crate::java) fn type_descriptor(ty: &super::Type) -> String {
    match ty {
        super::Type::Primitive(kind) => char::from(*kind).to_string(),
        super::Type::Object(name) => format!("L{name};"),
        super::Type::Array(dimensions, leaf) => format!(
            "{}{}",
            "[".repeat(usize::from(*dimensions)),
            type_descriptor(leaf)
        ),
    }
}

#[cfg(test)]
mod tests {
    mod array_clone;
    mod arrays_copy;
    mod atomic_constructor;
    mod atomic_reference;
    mod boolean_boxing;
    mod boxing;
    mod builder;
    mod character;
    mod constructor_chain;
    pub(super) mod database_path;
    mod dex_file_calls;
    mod enum_access;
    mod file;
    mod file_exists;
    mod fill_array;
    mod filled_new_array;
    mod handler_constructor;
    mod hash_set_add_all;
    mod int_ops;
    mod integer;
    mod interface_calls;
    mod managed_constructors;
    mod math_random;
    mod message_pool;
    mod monitors;
    mod object_equals_tests;
    mod path_element;
    mod path_list_lookup;
    mod reference_arrays;
    mod static_accesses;
    mod static_inheritance;
    mod string_construction;
    mod system_property;
    mod throws;
    mod virtual_calls;
    use super::*;
    pub(super) fn method(registers: u16, units: &[u16]) -> Method {
        Method {
            name: "<clinit>".into(),
            descriptor: "()V".into(),
            access_flags: 8,
            code: Some(Code {
                registers,
                incoming: 0,
                outgoing: 0,
                tries: 0,
                exceptions: None,
                units: units.to_vec(),
            }),
        }
    }
    pub(super) fn frame(method: &Method) -> Frame<'_> {
        let code = method.code.as_ref().unwrap();
        Frame {
            class: "Example".into(),
            method: MethodRef::Borrowed(method),
            source: None,
            registers: vec![Register::Uninitialized; usize::from(code.registers)],
            pc: 0,
            pending_result: None,
            constructor: None,
        }
    }
    #[test]
    fn constants_preserve_sign_and_bits_and_wide_moves_allow_overlap() {
        let m = method(
            8,
            &[
                0xf012, 0x0113, 0x8000, 0x0214, 0x4567, 0x89ab, 0x0315, 0x8000, 0x0418, 0x3210,
                0x7654, 0xba98, 0xfedc, 0x4504, 0x0e,
            ],
        );
        let mut f = frame(&m);
        f.run().unwrap();
        assert_eq!(f.get(0).unwrap(), Register::Word(u32::MAX));
        assert_eq!(f.get(1).unwrap(), Register::Word(0xffff_8000));
        assert_eq!(f.get(2).unwrap(), Register::Word(0x89ab_4567));
        assert_eq!(f.get(3).unwrap(), Register::Word(0x8000_0000));
        assert_eq!(f.wide(5).unwrap(), 0xfedc_ba98_7654_3210);
        for (opcode, units, expected) in [
            (0x16, vec![0xffff], u64::MAX),
            (0x17, vec![0, 0x8000], 0xffff_ffff_8000_0000),
            (0x19, vec![0x8000], 0x8000_0000_0000_0000),
        ] {
            let mut code = vec![opcode];
            code.extend(units);
            code.push(0x0e);
            let m = method(2, &code);
            let mut f = frame(&m);
            f.run().unwrap();
            assert_eq!(f.wide(0).unwrap(), expected);
        }
    }
    #[test]
    fn move_forms_and_null_object_conversion_respect_register_kinds() {
        let m = method(
            300,
            &[
                0x0012, 0x0108, 0, 0x0009, 299, 1, 0x0003, 298, 0, 0x0202, 298, 0x0e,
            ],
        );
        let mut f = frame(&m);
        f.run().unwrap();
        assert_eq!(f.get(299).unwrap(), Register::Reference(0));
        assert_eq!(f.get(2).unwrap(), Register::Word(0));
        let m = method(2, &[0x1012, 0x0108, 0, 0x0e]);
        assert!(matches!(
            frame(&m).run(),
            Err(Error::InvalidJavaBytecode { .. })
        ));
    }
    #[test]
    fn invalid_or_unsupported_code_does_not_fall_through_to_success() {
        for units in [
            vec![],
            vec![0x0014, 0],
            vec![0x1012],
            vec![0x0101, 0x0e],
            vec![0x0116, 0, 0x0e],
            vec![0x010e],
            vec![0x0100],
        ] {
            assert!(matches!(
                execute_initializer("Example", &method(2, &units)),
                Err(Error::InvalidJavaBytecode { .. })
            ));
        }
        assert!(matches!(
            execute_initializer("Example", &method(1, &[0x0012, 0x1071, 42, 0, 0x0e])),
            Err(Error::UnsupportedJavaBytecode {
                pc: 1,
                opcode: 0x71,
                ..
            })
        ));
    }
    pub(super) fn invocation_source(parameter: &str) -> super::super::source::Source {
        invocation_result_source(parameter, false)
    }
    fn invocation_result_source(parameter: &str, echo: bool) -> super::super::source::Source {
        let mut bytes = super::super::tests::minimal_dex();
        let mut strings: Vec<u32> = (0..4)
            .map(|i| u32::from_le_bytes(bytes[112 + i * 4..116 + i * 4].try_into().unwrap()))
            .collect();
        let shorty = format!(
            "{}{}",
            if echo {
                if parameter.starts_with(['L', '[']) {
                    "L"
                } else {
                    parameter
                }
            } else {
                "V"
            },
            if parameter.starts_with('L') || parameter.starts_with('[') {
                "L"
            } else {
                parameter
            }
        );
        for text in [parameter, &shorty] {
            strings.push(bytes.len() as u32);
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        let string_offset = bytes.len() as u32;
        for pointer in strings {
            bytes.extend_from_slice(&pointer.to_le_bytes());
        }
        bytes[56..60].copy_from_slice(&6_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&string_offset.to_le_bytes());
        let type_offset = bytes.len() as u32;
        for index in [0_u32, 1, 2, 4] {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        bytes[64..68].copy_from_slice(&4_u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&type_offset.to_le_bytes());
        let parameters = bytes.len() as u32;
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&3_u16.to_le_bytes());
        bytes[140..144].copy_from_slice(&5_u32.to_le_bytes());
        bytes[148..152].copy_from_slice(&parameters.to_le_bytes());
        if echo {
            bytes[144..148].copy_from_slice(&3_u32.to_le_bytes());
        }
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        super::super::source::Source::verified(
            "classes.dex".into(),
            &super::super::digest(bytes.as_slice()).unwrap(),
            bytes,
        )
        .unwrap()
    }
    fn install_static_method(
        engine: &mut crate::Engine,
        m: Method,
        source: super::super::source::Source,
    ) {
        let definition = droidvm_apk::dex::Class {
            name: "Ltest/Class;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![m],
        };
        let mut class = super::super::classes::RuntimeClass::new(definition).unwrap();
        class.source = Some(std::sync::Arc::new(source));
        engine
            .java_methods
            .classes
            .insert("test/Class".into(), class);
    }
    pub(super) fn ordinary(
        descriptor: &str,
        registers: u16,
        incoming: u16,
        units: &[u16],
    ) -> Method {
        let mut m = method(registers, units);
        m.name = "method".into();
        m.descriptor = descriptor.into();
        m.access_flags = 9;
        m.code.as_mut().unwrap().incoming = incoming;
        m
    }
    #[test]
    fn static_calls_copy_incoming_words_and_return_all_result_kinds_in_both_forms() {
        for parameter in ["I", "J", "D", "F", "Ljava/lang/Object;"] {
            let wide = matches!(parameter, "J" | "D");
            let reference = parameter.starts_with('L');
            let count = if wide { 2 } else { 1 };
            for ranged in [false, true] {
                let mut engine = crate::Engine::new().unwrap();
                let object = if reference {
                    super::super::instances::allocate(&mut engine, "Caller", "Ljava/lang/Object;")
                        .unwrap()
                } else {
                    0
                };
                let source = invocation_result_source(parameter, true);
                let return_opcode = if wide {
                    0x10
                } else if reference {
                    0x11
                } else {
                    0x0f
                };
                let target_body = ordinary(
                    &format!("({parameter}){parameter}"),
                    4,
                    count,
                    &[return_opcode | (4 - count) << 8],
                );
                install_static_method(
                    &mut engine,
                    target_body,
                    invocation_result_source(parameter, true),
                );
                let instruction = if ranged {
                    0x77 | count << 8
                } else {
                    0x71 | count << 12
                };
                let packed = if wide && !ranged { 0x10 } else { 0 };
                let result_opcode = if wide {
                    0x0b
                } else if reference {
                    0x0c
                } else {
                    0x0a
                };
                let mut caller = method(4, &[instruction, 0, packed, 0x0200 | result_opcode, 0x0e]);
                caller.code.as_mut().unwrap().outgoing = count;
                let mut f = frame(&caller);
                f.source = Some(SourceRef::Borrowed(&source));
                f.registers[0] = if reference {
                    Register::Reference(object)
                } else {
                    Register::Word(0xdead_beef)
                };
                f.registers[1] = Register::Word(0x1234_5678);
                f.run_with_engine(Some(&mut engine)).unwrap();
                assert_eq!(f.get(2).unwrap(), f.get(0).unwrap());
                if wide {
                    assert_eq!(f.wide(2).unwrap(), 0x1234_5678_dead_beef);
                }
                assert_eq!(engine.java_methods.execution_depth, 0);
                assert_eq!(
                    engine.java_methods.classes["test/Class"].state,
                    super::super::classes::State::Initialized
                );
            }
        }
    }

    fn direct_instance(
        engine: &mut crate::Engine,
        mut body: Method,
        source: super::super::source::Source,
    ) -> u64 {
        body.access_flags = 2;
        install_static_method(engine, body, source);
        let object =
            super::super::instances::allocate(engine, "test/Class", "Ltest/Class;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        object
    }
    #[test]
    fn private_direct_calls_copy_this_parameters_and_typed_results_in_both_encodings() {
        for parameter in ["I", "F", "J", "D", "Ljava/lang/Object;"] {
            let wide = matches!(parameter, "J" | "D");
            let reference = parameter.starts_with('L');
            let words = if wide { 2 } else { 1 };
            let count = words + 1;
            for ranged in [false, true] {
                let mut engine = crate::Engine::new().unwrap();
                let opcode = if wide {
                    0x10
                } else if reference {
                    0x11
                } else {
                    0x0f
                };
                let body = ordinary(
                    &format!("({parameter}){parameter}"),
                    6,
                    count,
                    &[opcode | ((6 - words) << 8)],
                );
                let object =
                    direct_instance(&mut engine, body, invocation_result_source(parameter, true));
                let argument = if reference {
                    Register::Reference(engine.new_string("argument").unwrap())
                } else {
                    Register::Word(0xdead_beef)
                };
                // Instance calls do not actively initialize their declaring class.
                engine
                    .java_methods
                    .classes
                    .get_mut("test/Class")
                    .unwrap()
                    .state = super::super::classes::State::Uninitialized;
                let source = invocation_result_source(parameter, true);
                let invoke = if ranged {
                    0x76 | count << 8
                } else {
                    0x70 | count << 12
                };
                let packed = if ranged {
                    0
                } else if wide {
                    0x210
                } else {
                    0x10
                };
                let result = if wide {
                    0x0b
                } else if reference {
                    0x0c
                } else {
                    0x0a
                };
                let mut caller = method(5, &[invoke, 0, packed, 0x0300 | result, 0x0e]);
                caller.code.as_mut().unwrap().outgoing = count;
                let mut f = frame(&caller);
                f.class = "test/Class".into();
                f.source = Some(SourceRef::Borrowed(&source));
                f.registers[0] = Register::Reference(object);
                f.registers[1] = argument;
                f.registers[2] = Register::Word(0x1234_5678);
                f.run_with_engine(Some(&mut engine)).unwrap();
                assert_eq!(f.get(3).unwrap(), argument);
                if wide {
                    assert_eq!(f.wide(3).unwrap(), 0x1234_5678_dead_beef);
                }
                assert_eq!(engine.java_methods.execution_depth, 0);
                assert_eq!(
                    engine.java_methods.classes["test/Class"].state,
                    super::super::classes::State::Uninitialized
                );
            }
        }
    }
    #[test]
    fn private_direct_receiver_is_copied_to_the_first_incoming_register() {
        let mut engine = crate::Engine::new().unwrap();
        let body = ordinary("(Ljava/lang/Object;)Ljava/lang/Object;", 4, 2, &[0x0211]);
        let object = direct_instance(
            &mut engine,
            body,
            invocation_result_source("Ljava/lang/Object;", true),
        );
        let other = engine.new_string("different argument").unwrap();
        let source = invocation_result_source("Ljava/lang/Object;", true);
        let mut caller = method(3, &[0x2070, 0, 0x10, 0x020c, 0x0e]);
        caller.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&caller);
        f.class = "test/Class".into();
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Reference(object);
        f.registers[1] = Register::Reference(other);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(2).unwrap(), Register::Reference(object));
    }
    #[test]
    fn private_direct_callee_retains_its_own_dex_references_and_vm_depth_limit() {
        let mut engine = crate::Engine::new().unwrap();
        install_field_owner(&mut engine, "I", droidvm_apk::dex::InitialValue::Int(91));
        let class = engine.java_methods.classes.get_mut("test/Class").unwrap();
        let mut body = ordinary("(I)I", 3, 2, &[0x0060, 0, 0x000f]);
        body.access_flags = 2;
        std::sync::Arc::get_mut(&mut class.definition)
            .unwrap()
            .methods
            .push(body);
        class.source = Some(Arc::new(static_field_source("I")));
        let object =
            super::super::instances::allocate(&mut engine, "test/Class", "Ltest/Class;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        let source = invocation_result_source("I", true);
        let mut caller = method(3, &[0x2070, 0, 0x10, 0x020a, 0x0e]);
        caller.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&caller);
        f.class = "test/Class".into();
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Reference(object);
        f.registers[1] = Register::Word(7);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(2).unwrap(), Register::Word(91));
        let mut recursive = ordinary("(I)V", 2, 2, &[0x2070, 0, 0x10, 0x0e]);
        recursive.code.as_mut().unwrap().outgoing = 2;
        let object = direct_instance(&mut engine, recursive, invocation_source("I"));
        let source = invocation_source("I");
        let mut caller = method(2, &[0x2070, 0, 0x10, 0x0e]);
        caller.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&caller);
        f.class = "test/Class".into();
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Reference(object);
        f.registers[1] = Register::Word(7);
        assert!(
            matches!(f.run_with_engine(Some(&mut engine)),Err(Error::InvalidJavaMethod(reason)) if reason.contains("depth"))
        );
        assert_eq!(engine.java_methods.execution_depth, 0);
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }

    #[test]
    fn private_direct_uses_the_declaring_body_even_when_the_receiver_subclass_hides_the_name() {
        let mut engine = crate::Engine::new().unwrap();
        direct_instance(
            &mut engine,
            ordinary("(I)I", 2, 2, &[0x010f]),
            invocation_result_source("I", true),
        );
        let mut hiding = ordinary("(I)I", 3, 2, &[0x9012, 0x000f]);
        hiding.access_flags = 2;
        let definition = droidvm_apk::dex::Class {
            name: "LChild;".into(),
            parent: Some("Ltest/Class;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![hiding],
        };
        engine.java_methods.classes.insert(
            "Child".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
        let object = super::super::instances::allocate(&mut engine, "Caller", "LChild;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        let source = invocation_result_source("I", true);
        let mut caller = method(3, &[0x2070, 0, 0x10, 0x020a, 0x0e]);
        caller.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&caller);
        f.class = "test/Class".into();
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Reference(object);
        f.registers[1] = Register::Word(7);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(2).unwrap(), Register::Word(7));
    }
    #[test]
    fn private_direct_void_executes_callee_effects_and_cannot_supply_an_object_result() {
        let mut engine = crate::Engine::new().unwrap();
        install_field_owner(&mut engine, "I", droidvm_apk::dex::InitialValue::Int(0));
        let mut body = ordinary("(I)V", 2, 2, &[0x0167, 0, 0x0e]);
        body.access_flags = 2;
        let class = engine.java_methods.classes.get_mut("test/Class").unwrap();
        Arc::get_mut(&mut class.definition)
            .unwrap()
            .methods
            .push(body);
        class.source = Some(Arc::new(static_field_source("I")));
        let object =
            super::super::instances::allocate(&mut engine, "Caller", "Ltest/Class;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        let source = invocation_source("I");
        for bad_result in [false, true] {
            let units = if bad_result {
                vec![0x2070, 0, 0x10, 0x020c, 0x0e]
            } else {
                vec![0x2070, 0, 0x10, 0x0e]
            };
            let mut caller = method(3, &units);
            caller.code.as_mut().unwrap().outgoing = 2;
            let mut f = frame(&caller);
            f.class = "test/Class".into();
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Reference(object);
            f.registers[1] = Register::Word(7);
            f.registers[2] = Register::Word(88);
            let result = f.run_with_engine(Some(&mut engine));
            if bad_result {
                assert!(matches!(result, Err(Error::InvalidJavaBytecode { .. })));
            } else {
                result.unwrap();
            }
            assert_eq!(
                engine.java_methods.classes["test/Class"].fields[&("method".into(), "I".into())],
                super::super::values::Value::Int(7)
            );
            assert_eq!(f.get(2).unwrap(), Register::Word(88));
        }
    }
    #[test]
    fn private_direct_bad_receivers_access_declarations_and_frames_never_return_a_result() {
        use super::super::instances::Construction;
        let mut engine = crate::Engine::new().unwrap();
        let object = direct_instance(
            &mut engine,
            ordinary("(I)I", 3, 2, &[0x020f]),
            invocation_result_source("I", true),
        );
        let source = invocation_result_source("I", true);
        for (caller, receiver, state) in [
            ("Other", object, Construction::Complete),
            ("test/Class", 0, Construction::Complete),
            ("test/Class", 17, Construction::Complete),
            ("test/Class", object, Construction::Allocated),
            ("test/Class", object, Construction::Running(99)),
        ] {
            engine
                .java_instances
                .values
                .get_mut(&object)
                .unwrap()
                .construction = state;
            let mut m = method(3, &[0x2070, 0, 0x10, 0x020a, 0x0e]);
            m.code.as_mut().unwrap().outgoing = 2;
            let mut f = frame(&m);
            f.class = caller.into();
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Reference(receiver);
            f.registers[1] = Register::Word(7);
            f.registers[2] = Register::Word(88);
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
            assert_eq!(f.get(2).unwrap(), Register::Word(88));
            assert_eq!(engine.java_methods.execution_depth, 0);
        }
        for (flags, incoming, tries) in [
            (1, 2, 0),
            (10, 2, 0),
            (0x102, 2, 0),
            (0x22, 2, 0),
            (2, 1, 0),
            (2, 2, 1),
        ] {
            let mut body = ordinary("(I)I", 3, incoming, &[0x020f]);
            body.code.as_mut().unwrap().tries = tries;
            let object = direct_instance(&mut engine, body, invocation_result_source("I", true));
            let class = engine.java_methods.classes.get_mut("test/Class").unwrap();
            Arc::get_mut(&mut class.definition).unwrap().methods[0].access_flags = flags;
            let mut m = method(3, &[0x2070, 0, 0x10, 0x020a, 0x0e]);
            m.code.as_mut().unwrap().outgoing = 2;
            let mut f = frame(&m);
            f.class = "test/Class".into();
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Reference(object);
            f.registers[1] = Register::Word(7);
            f.registers[2] = Register::Word(88);
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
            assert_eq!(f.get(2).unwrap(), Register::Word(88));
            assert_eq!(engine.java_methods.execution_depth, 0);
        }
    }
    #[test]
    fn callee_uses_its_own_dex_reference_table_and_restores_depth_after_failure() {
        let mut engine = crate::Engine::new().unwrap();
        install_field_owner(&mut engine, "I", droidvm_apk::dex::InitialValue::Int(91));
        let class = engine.java_methods.classes.get_mut("test/Class").unwrap();
        std::sync::Arc::get_mut(&mut class.definition)
            .unwrap()
            .methods
            .push(ordinary("(I)I", 2, 1, &[0x0060, 0, 0x000f]));
        class.source = Some(std::sync::Arc::new(static_field_source("I")));
        let source = invocation_result_source("I", true);
        let mut caller = method(2, &[0x1071, 0, 0, 0x010a, 0x0e]);
        caller.code.as_mut().unwrap().outgoing = 1;
        let mut f = frame(&caller);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Word(7);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(1).unwrap(), Register::Word(91));
        // Recurse through a real invoke-static until the shared depth gate stops it.
        let mut recursive = ordinary("(I)V", 1, 1, &[0x1071, 0, 0, 0x0e]);
        recursive.code.as_mut().unwrap().outgoing = 1;
        install_static_method(&mut engine, recursive, invocation_source("I"));
        let source = invocation_source("I");
        let mut f = frame(&caller);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Word(7);
        assert!(
            matches!(f.run_with_engine(Some(&mut engine)), Err(Error::InvalidJavaMethod(reason)) if reason.contains("depth"))
        );
        assert_eq!(engine.java_methods.execution_depth, 0);
        assert_eq!(engine.java_methods.initialization_depth, 0);
        let m = ordinary("()I", 1, 0, &[0x7012, 0x000f]);
        assert_eq!(
            execute_static("test/Class", &m, None, &[], Some(&mut engine)).unwrap(),
            Returned::Word(7)
        );
    }
    #[test]
    fn nested_static_calls_use_vm_frames_on_a_small_host_stack() {
        std::thread::Builder::new().stack_size(512 * 1024).spawn(|| {
            let mut engine = crate::Engine::new().unwrap();
            let source = invocation_source("I");
            let mut recursive = ordinary("(I)V", 1, 1, &[0x1071, 0, 0, 0x0e]);
            recursive.code.as_mut().unwrap().outgoing = 1;
            install_static_method(&mut engine, recursive, invocation_source("I"));
            let mut root = ordinary("()V", 1, 0, &[0x0012, 0x1071, 0, 0, 0x0e]);
            root.code.as_mut().unwrap().outgoing = 1;
            assert!(matches!(execute_static("Caller", &root, Some(&source), &[], Some(&mut engine)), Err(Error::InvalidJavaMethod(reason)) if reason.contains("depth")));
            assert_eq!(engine.java_methods.execution_depth, 0);
            assert_eq!(engine.java_methods.initialization_depth, 0);
        }).unwrap().join().unwrap();
    }
    #[test]
    fn returns_reject_wrong_types_missing_values_and_bad_frame_windows() {
        for (descriptor, registers, incoming, units, args) in [
            ("()V", 1, 0, vec![0x000f], vec![]),
            ("()I", 1, 0, vec![0x0e], vec![]),
            ("()I", 1, 0, vec![0x000f], vec![]),
            ("()J", 1, 0, vec![0x0012, 0x0010], vec![]),
            ("()Ljava/lang/Object;", 1, 0, vec![0x1012, 0x0011], vec![]),
            (
                "(J)J",
                1,
                2,
                vec![0x0010],
                vec![Register::Word(1), Register::Word(2)],
            ),
            ("(I)I", 2, 0, vec![0x000f], vec![Register::Word(1)]),
            ("(I)I", 2, 1, vec![0x010f], vec![Register::Reference(1)]),
            ("(I)I", 2, 1, vec![0x000f], vec![Register::Word(1)]), // locals remain uninitialized
        ] {
            let m = ordinary(descriptor, registers, incoming, &units);
            assert!(
                execute_static("Example", &m, None, &args, None).is_err(),
                "{descriptor} {units:?}"
            );
        }
        let m = ordinary("()Ljava/lang/Object;", 1, 0, &[0x0012, 0x0011]);
        assert_eq!(
            execute_static("Example", &m, None, &[], None).unwrap(),
            Returned::Reference(0)
        );
        let mut engine = crate::Engine::new().unwrap();
        let object =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/lang/Object;").unwrap();
        let m = ordinary("(Ljava/lang/String;)V", 1, 1, &[0x0e]);
        assert!(execute_static(
            "Example",
            &m,
            None,
            &[Register::Reference(object)],
            Some(&mut engine)
        )
        .is_err());
        let m = ordinary("()Ljava/lang/String;", 1, 0, &[0x0011]);
        let mut f = frame(&m);
        f.registers[0] = Register::Reference(object);
        assert!(f.run_with_engine(Some(&mut engine)).is_err());
    }
    #[test]
    fn shared_instruction_budget_and_unavailable_method_forms_do_not_report_success() {
        let mut engine = crate::Engine::new().unwrap();
        let m = ordinary("()V", 0, 0, &[0, 0x0e]);
        engine.java_methods.execution_depth = 1;
        engine.java_methods.execution_steps = 99_999;
        assert!(
            matches!(execute_static("Example", &m, None, &[], Some(&mut engine)), Err(Error::InvalidJavaBytecode { reason, .. }) if reason.contains("budget"))
        );
        assert_eq!(engine.java_methods.execution_depth, 1);
        engine.java_methods.execution_depth = 0;
        assert_eq!(
            execute_static("Example", &m, None, &[], Some(&mut engine)).unwrap(),
            Returned::Void
        );
        assert_eq!(engine.java_methods.execution_depth, 0);
        let mut declared = ordinary("()V", 0, 0, &[0x0e]);
        declared.access_flags = 0x20009;
        assert_eq!(
            execute_static("Example", &declared, None, &[], Some(&mut engine)).unwrap(),
            Returned::Void
        );
        for flags in [0x109, 0x409, 0x29, 0x20029, 1] {
            let mut m = ordinary("()V", 0, 0, &[0x0e]);
            m.access_flags = flags;
            assert!(matches!(
                execute_static("Example", &m, None, &[], Some(&mut engine)),
                Err(Error::JavaBytecodeExecutionUnavailable { .. })
            ));
        }
        let mut m = ordinary("()V", 0, 0, &[0x0e]);
        m.code.as_mut().unwrap().tries = 1;
        assert!(execute_static("Example", &m, None, &[], Some(&mut engine)).is_err());
        m.code = None;
        assert!(execute_static("Example", &m, None, &[], Some(&mut engine)).is_err());
        assert_eq!(engine.java_methods.execution_depth, 0);
    }
    #[test]
    fn result_must_immediately_follow_an_invocation_and_match_its_kind() {
        let source = invocation_result_source("I", true);
        let mut engine = crate::Engine::new().unwrap();
        install_static_method(
            &mut engine,
            ordinary("(I)I", 1, 1, &[0x000f]),
            invocation_result_source("I", true),
        );
        for tail in [
            vec![0x000b, 0x0e],
            vec![0x000c, 0x0e],
            vec![0, 0x000a, 0x0e],
            vec![0x000a, 0x000a, 0x0e],
        ] {
            let mut units = vec![0x1071, 0, 0];
            units.extend(tail);
            let mut m = method(2, &units);
            m.code.as_mut().unwrap().outgoing = 1;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Word(7);
            assert!(matches!(
                f.run_with_engine(Some(&mut engine)),
                Err(Error::InvalidJavaBytecode { .. })
            ));
            assert_eq!(engine.java_methods.execution_depth, 0);
        }
        let m = method(1, &[0x000a, 0x0e]);
        assert!(frame(&m).run().is_err());
    }
    #[test]
    fn static_invocation_forms_decode_word_counts_and_register_types() {
        for parameter in ["I", "J", "Ljava/lang/Object;"] {
            let source = invocation_source(parameter);
            let count = if parameter == "J" { 2_u16 } else { 1 };
            for instruction in [0x71 | count << 12, 0x77 | count << 8] {
                let packed = if instruction as u8 == 0x71 && count == 2 {
                    0x0010
                } else {
                    0
                };
                let mut m = method(2, &[instruction, 0, packed]);
                m.code.as_mut().unwrap().outgoing = count;
                let mut f = frame(&m);
                f.source = Some(SourceRef::Borrowed(&source));
                f.registers = if parameter == "Ljava/lang/Object;" {
                    vec![Register::Reference(0x1234), Register::Uninitialized]
                } else {
                    vec![Register::Word(42), Register::Word(1)]
                };
                let target = f.static_target(instruction).unwrap();
                assert_eq!(target.owner, "Ltest/Class;");
                assert_eq!(target.descriptor, format!("({parameter})V"));
                assert!(matches!(
                    f.run(),
                    Err(Error::JavaInvocationUnavailable { pc: 0, .. })
                ));
            }
        }
    }
    #[test]
    fn invalid_invocation_operands_never_reach_the_linking_boundary() {
        let source = invocation_source("J");
        for units in [
            vec![0x6071, 0, 0],    // More than five 35c words.
            vec![0x2071, 0, 0],    // Wide words must be consecutive.
            vec![0x2071, 1, 0x10], // Missing method index.
            vec![0x1071, 0, 0],    // Descriptor requires two words.
            vec![0x2071, 0],       // Truncated register list.
            vec![0x0277, 0, 1],    // Range exceeds frame.
        ] {
            let mut m = method(2, &units);
            m.code.as_mut().unwrap().outgoing = 2;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers = vec![Register::Word(1); 2];
            assert!(matches!(f.run(), Err(Error::InvalidJavaBytecode { .. })));
        }
        let mut m = method(2, &[0x2071, 0, 0x10]);
        m.code.as_mut().unwrap().outgoing = 1;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        assert!(matches!(f.run(), Err(Error::InvalidJavaBytecode { .. })));
        let source = invocation_source("Ljava/lang/Object;");
        let mut m = method(1, &[0x1071, 0, 0]);
        m.code.as_mut().unwrap().outgoing = 1;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Word(7);
        assert!(matches!(f.run(), Err(Error::InvalidJavaBytecode { .. })));
    }
    #[test]
    fn new_instance_uses_the_callers_type_table_and_keeps_constructor_execution_separate() {
        let bytes = super::super::tests::minimal_dex();
        let source = super::super::source::Source::from_bytes("classes.dex".into(), bytes).unwrap();
        let definition = source
            .dex()
            .unwrap()
            .class("Ltest/Class;")
            .unwrap()
            .unwrap();
        let mut engine = crate::Engine::new().unwrap();
        engine.java_methods.classes.insert(
            "test/Class".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
        let m = method(1, &[0x0022, 0, 0x0e]);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.run_with_engine(Some(&mut engine)).unwrap();
        let Register::Reference(object) = f.get(0).unwrap() else {
            panic!("new-instance did not produce a reference")
        };
        assert_eq!(
            super::super::instances::object_class(&engine, object).unwrap(),
            engine.intern_class("test/Class").unwrap()
        );
        assert_eq!(engine.java_instances.values.len(), 1);
        // No constructor declaration or method body was created by allocation.
        assert!(engine.java_methods.classes["test/Class"]
            .definition
            .methods
            .iter()
            .all(|method| method.name != "<init>"));
    }
    #[test]
    fn new_instance_checks_destination_type_and_encoding_before_allocating() {
        let source = super::super::source::Source::from_bytes(
            "classes.dex".into(),
            super::super::tests::minimal_dex(),
        )
        .unwrap();
        let mut engine = crate::Engine::new().unwrap();
        for (registers, units) in [
            (0, vec![0x0022, 0]),
            (1, vec![0x0022]),
            (1, vec![0x0022, 3]),
        ] {
            let m = method(registers, &units);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            assert!(matches!(
                f.run_with_engine(Some(&mut engine)),
                Err(Error::InvalidJavaBytecode { .. })
            ));
        }
        assert!(engine.java_instances.values.is_empty());
    }
    #[test]
    fn dex_array_creation_and_length_use_real_types_and_allow_register_overlap() {
        let mut engine = crate::Engine::new().unwrap();
        for descriptor in ["[I", "[Ljava/lang/Object;", "[[D"] {
            let source = invocation_source(descriptor);
            let m = method(2, &[0x3012, 0x0123, 3, 0x1021, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.run_with_engine(Some(&mut engine)).unwrap();
            assert_eq!(f.get(0).unwrap(), Register::Word(3));
            let Register::Reference(object) = f.get(1).unwrap() else {
                panic!("array reference expected")
            };
            assert_eq!(
                super::super::arrays::descriptor(&engine, object),
                Some(descriptor)
            );
            assert_eq!(super::super::arrays::length(&engine, object).unwrap(), 3);
            let m = method(1, &[0x2012, 0x0023, 3, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.run_with_engine(Some(&mut engine)).unwrap();
            let Register::Reference(object) = f.get(0).unwrap() else {
                panic!("array reference expected")
            };
            assert_eq!(super::super::arrays::length(&engine, object).unwrap(), 2);
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/Object"].state,
            super::super::classes::State::Uninitialized
        );
    }
    #[test]
    fn dex_array_instructions_reject_bad_registers_types_and_lengths() {
        let source = invocation_source("[I");
        let mut engine = crate::Engine::new().unwrap();
        for units in [
            vec![0x0123, 3],
            vec![0x0023],
            vec![0x0023, 4],
            vec![0x0023, 1],
            vec![0x0021],
            vec![0x2021],
        ] {
            let m = method(1, &units);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Word(3);
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
        }
        let m = method(1, &[0x0023, 3]);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Word(u32::MAX);
        assert!(matches!(
            f.run_with_engine(Some(&mut engine)),
            Err(Error::InvalidJavaArray(_))
        ));
        assert!(super::super::arrays::length(&engine, 0).is_err());
    }
    fn array_list_constructor_source() -> super::super::source::Source {
        let mut bytes = super::super::tests::minimal_dex();
        for (index, text) in [(0, "Ljava/util/ArrayList;"), (3, "<init>")] {
            let offset = bytes.len() as u32;
            bytes[112 + index * 4..116 + index * 4].copy_from_slice(&offset.to_le_bytes());
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        // Caller references a boot class, not an APK definition of that class.
        bytes[96..104].fill(0);
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        super::super::source::Source::from_bytes("classes.dex".into(), bytes).unwrap()
    }
    #[test]
    fn both_direct_constructor_forms_execute_and_keep_receiver_reference() {
        let source = array_list_constructor_source();
        let mut engine = crate::Engine::new().unwrap();
        for instruction in [0x1070, 0x0176] {
            let object =
                super::super::instances::allocate(&mut engine, "Caller", "Ljava/util/ArrayList;")
                    .unwrap();
            let mut m = method(1, &[instruction, 0, 0, 0x0e]);
            m.code.as_mut().unwrap().outgoing = 1;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Reference(object);
            f.run_with_engine(Some(&mut engine)).unwrap();
            assert_eq!(f.get(0).unwrap(), Register::Reference(object));
            assert_eq!(
                engine.java_instances.values[&object].construction,
                super::super::instances::Construction::Complete
            );
        }
    }
    #[test]
    fn constructor_invocation_rejects_bad_word_counts_and_receivers_before_execution() {
        let source = array_list_constructor_source();
        let mut engine = crate::Engine::new().unwrap();
        for (instruction, receiver) in [
            (0x0070, Register::Reference(0)),
            (0x2070, Register::Reference(0)),
            (0x1070, Register::Word(7)),
            (0x1070, Register::Reference(0)),
        ] {
            let mut m = method(1, &[instruction, 0, 0]);
            m.code.as_mut().unwrap().outgoing = 2;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = receiver;
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
        }
    }
    fn static_field_source(descriptor: &str) -> super::super::source::Source {
        // Add a field reference to the fixture's external test/Class owner.
        let mut bytes = super::super::tests::minimal_dex();
        let type_string = bytes.len() as u32;
        bytes.push(descriptor.len() as u8);
        bytes.extend_from_slice(descriptor.as_bytes());
        bytes.push(0);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        let strings = bytes.len() as u32;
        let old: Vec<u8> = bytes[112..128].to_vec();
        bytes.extend_from_slice(&old);
        bytes.extend_from_slice(&type_string.to_le_bytes());
        bytes[56..60].copy_from_slice(&5_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&strings.to_le_bytes());
        let types = bytes.len() as u32;
        for value in [0_u32, 1, 2, 4] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes[64..68].copy_from_slice(&4_u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&types.to_le_bytes());
        let fields = bytes.len() as u32;
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&3_u16.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes[80..84].copy_from_slice(&1_u32.to_le_bytes());
        bytes[84..88].copy_from_slice(&fields.to_le_bytes());
        bytes[96..104].fill(0);
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        super::super::source::Source::from_bytes("fields.dex".into(), bytes).unwrap()
    }
    fn install_field_owner(
        engine: &mut crate::Engine,
        descriptor: &str,
        seed: droidvm_apk::dex::InitialValue,
    ) {
        let definition = droidvm_apk::dex::Class {
            name: "Ltest/Class;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![droidvm_apk::dex::Field {
                name: "method".into(),
                descriptor: descriptor.into(),
                access_flags: 9,
                is_static: true,
                initial_value: Some(seed),
                initial_value_explicit: true,
            }],
            methods: vec![],
        };
        engine.java_methods.classes.insert(
            "test/Class".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
    }

    fn instance_field_fixture(engine: &mut crate::Engine, descriptor: &str) -> u64 {
        install_field_owner(engine, descriptor, droidvm_apk::dex::InitialValue::Int(0));
        let class = engine.java_methods.classes.get_mut("test/Class").unwrap();
        let field = &mut std::sync::Arc::get_mut(&mut class.definition)
            .unwrap()
            .fields[0];
        field.access_flags = 1;
        field.is_static = false;
        field.initial_value = None;
        field.initial_value_explicit = false;
        let object = super::super::instances::allocate(engine, "Caller", "Ltest/Class;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        object
    }
    #[test]
    fn dex_instance_field_kinds_roundtrip_through_file_local_field_ids() {
        let mut engine = crate::Engine::new().unwrap();
        for (descriptor, kind, input, expected) in [
            ("I", 0, u64::from(u32::MAX), u64::from(u32::MAX)),
            ("F", 0, 0x7fc0_1234, 0x7fc0_1234),
            ("J", 1, u64::MAX, u64::MAX),
            ("D", 1, 0x7ff8_1234_5678_9abc, 0x7ff8_1234_5678_9abc),
            ("Z", 3, 1, 1),
            ("B", 4, 0x80, 0xffff_ff80),
            ("C", 5, 0xffff_abcd, 0xabcd),
            ("S", 6, 0x8000, 0xffff_8000),
        ] {
            let object = instance_field_fixture(&mut engine, descriptor);
            let source = static_field_source(descriptor);
            let m = method(6, &[0x2059 + kind, 0, 0x2352 + kind, 0, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[2] = Register::Reference(object);
            if kind == 1 {
                f.set_wide(0, input).unwrap();
            } else {
                f.registers[0] = Register::Word(input as u32);
            }
            f.run_with_engine(Some(&mut engine)).unwrap();
            if kind == 1 {
                assert_eq!(f.wide(3).unwrap(), expected);
            } else {
                assert_eq!(f.get(3).unwrap(), Register::Word(expected as u32));
            }
        }
        let object = instance_field_fixture(&mut engine, "Ljava/lang/Class;");
        let mirror = super::super::types::resolve(&mut engine, "Caller", "I").unwrap();
        let source = static_field_source("Ljava/lang/Class;");
        let m = method(3, &[0x105b, 0, 0x1254, 0, 0x0e]);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Reference(mirror);
        f.registers[1] = Register::Reference(object);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(2).unwrap(), Register::Reference(mirror));
    }
    #[test]
    fn dex_instance_fields_reject_bad_encoding_without_overwriting_registers_or_storage() {
        let mut engine = crate::Engine::new().unwrap();
        let object = instance_field_fixture(&mut engine, "I");
        let source = static_field_source("I");
        for units in [
            vec![0x2052],
            vec![0xf052, 0, 0x0e],
            vec![0x2f52, 0, 0x0e],
            vec![0x2052, 1, 0x0e],
            vec![0x2054, 0, 0x0e],
            vec![0x2553, 0, 0x0e],
        ] {
            let m = method(6, &units);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Word(91);
            f.registers[2] = Register::Reference(object);
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
            assert_eq!(f.get(0).unwrap(), Register::Word(91));
        }
        for reference in [Register::Word(7), Register::Word(0)] {
            let m = method(2, &[0x1052, 0, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Word(91);
            f.registers[1] = reference;
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
            assert_eq!(f.get(0).unwrap(), Register::Word(91));
        }
        let m = method(2, &[0x1052, 0, 0x0e]);
        let mut f = frame(&m);
        f.registers[1] = Register::Reference(object);
        assert!(f.run_with_engine(Some(&mut engine)).is_err());
        assert_eq!(
            engine.java_instances.values[&object].fields
                [&("test/Class".into(), "method".into(), "I".into())],
            super::super::values::Value::Int(0)
        );
    }
    #[test]
    fn dex_static_field_scalar_and_reference_roundtrips_use_the_source_field_table() {
        let mut engine = crate::Engine::new().unwrap();
        install_field_owner(&mut engine, "I", droidvm_apk::dex::InitialValue::Int(2));
        let source = static_field_source("I");
        let m = method(2, &[0x7012, 0x0067, 0, 0x0160, 0, 0x0e]);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(1).unwrap(), Register::Word(7));
        install_field_owner(
            &mut engine,
            "Ljava/util/List;",
            droidvm_apk::dex::InitialValue::Null,
        );
        let source = static_field_source("Ljava/util/List;");
        let object =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/util/ArrayList;")
                .unwrap();
        let m = method(2, &[0x0069, 0, 0x0162, 0, 0x0e]);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Reference(object);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(1).unwrap(), Register::Reference(object));
    }
    #[test]
    fn dex_static_field_bad_indices_registers_and_opcode_types_fail() {
        let mut engine = crate::Engine::new().unwrap();
        install_field_owner(&mut engine, "I", droidvm_apk::dex::InitialValue::Int(2));
        let source = static_field_source("I");
        for units in [
            vec![0x0160, 0],
            vec![0x0060],
            vec![0x0060, 1],
            vec![0x0061, 0],
            vec![0x0069, 0],
        ] {
            let m = method(1, &units);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Word(7);
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
        }
    }
    #[test]
    fn dex_char_array_elements_zero_extend_loads_truncate_stores_and_allow_aliasing() {
        let mut engine = crate::Engine::new().unwrap();
        let object = super::super::arrays::allocate(&mut engine, "Caller", "[C", 1).unwrap();
        for bits in [0_u32, 0x8000, 0xffff, 0xffff_d800, 0x1234_0041] {
            let m = method(4, &[0x0050, 0x0201, 0x0349, 0x0201, 0x0e]);
            let mut f = frame(&m);
            f.registers[0] = Register::Word(bits);
            f.registers[1] = Register::Reference(object);
            f.registers[2] = Register::Word(0);
            f.run_with_engine(Some(&mut engine)).unwrap();
            assert_eq!(f.get(3).unwrap(), Register::Word(bits & 0xffff));
        }
        let m = method(2, &[0x0049, 0x0100, 0x0e]);
        let mut f = frame(&m);
        f.registers[0] = Register::Reference(object);
        f.registers[1] = Register::Word(0);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(0).unwrap(), Register::Word(65));
        let m = method(2, &[0x0149, 0x0100, 0x0e]);
        let mut f = frame(&m);
        f.registers[0] = Register::Reference(object);
        f.registers[1] = Register::Word(0);
        f.run_with_engine(Some(&mut engine)).unwrap();
        assert_eq!(f.get(1).unwrap(), Register::Word(65));
    }
    #[test]
    fn dex_char_access_checks_registers_reference_index_and_type_before_mutation() {
        let mut engine = crate::Engine::new().unwrap();
        let object = super::super::arrays::allocate(&mut engine, "Caller", "[C", 1).unwrap();
        super::super::arrays::set_char(&mut engine, object, 0, 0xabcd).unwrap();
        let short = super::super::arrays::allocate(&mut engine, "Caller", "[S", 1).unwrap();
        for (units, reference, index, value) in [
            (
                vec![0x0050, 0x0201, 0x0e],
                Register::Reference(object),
                Register::Word(0),
                Register::Reference(object),
            ),
            (
                vec![0x0049, 0x0201, 0x0e],
                Register::Reference(object),
                Register::Reference(object),
                Register::Word(7),
            ),
            (
                vec![0x0050, 0x0201, 0x0e],
                Register::Word(7),
                Register::Word(0),
                Register::Word(7),
            ),
            (
                vec![0x0049, 0x0201, 0x0e],
                Register::Word(0),
                Register::Word(0),
                Register::Word(7),
            ),
            (
                vec![0x0050, 0x0201, 0x0e],
                Register::Reference(short),
                Register::Word(0),
                Register::Word(7),
            ),
            (
                vec![0x0049, 0x0201, 0x0e],
                Register::Reference(object),
                Register::Word(u32::MAX),
                Register::Word(7),
            ),
            (
                vec![0x0050, 0x0201, 0x0e],
                Register::Reference(object),
                Register::Word(1),
                Register::Word(7),
            ),
            (
                vec![0x0349, 0x0201, 0x0e],
                Register::Reference(object),
                Register::Word(0),
                Register::Word(7),
            ),
            (
                vec![0x0050, 0x0301, 0x0e],
                Register::Reference(object),
                Register::Word(0),
                Register::Word(7),
            ),
            (
                vec![0x0049],
                Register::Reference(object),
                Register::Word(0),
                Register::Word(7),
            ),
        ] {
            let m = method(3, &units);
            let mut f = frame(&m);
            f.registers = vec![value, reference, index];
            let cursor = engine.objects.next;
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
            assert_eq!(f.get(0).unwrap(), value);
            assert_eq!(engine.objects.next, cursor);
            assert_eq!(
                super::super::arrays::get_char(&engine, object, 0).unwrap(),
                0xabcd
            );
        }
    }
    fn string_native_source(name: &str) -> super::super::source::Source {
        string_method_source(name, "[C", "L")
    }
    fn string_method_source(
        name: &str,
        result: &str,
        shorty: &str,
    ) -> super::super::source::Source {
        bootstrap_method_source("Ljava/lang/String;", name, result, shorty)
    }
    #[test]
    fn dex_lock_constructor_and_interface_calls() {
        let mut e = crate::Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let lock = "Ljava/util/concurrent/locks/ReentrantLock;";
        let interface = "Ljava/util/concurrent/locks/Lock;";
        let mut id = Register::Word(0);
        for (owner, name, opcode) in [
            (lock, "<init>", 0x1070),
            (interface, "lock", 0x1072),
            (interface, "unlock", 0x1072),
        ] {
            let source = bootstrap_method_source(owner, name, "V", "V");
            let mut units = vec![];
            if name == "<init>" {
                units.extend([0x22, 0]);
            }
            units.extend([opcode, 0, 0, 0x0e]);
            let mut m = method(1, &units);
            m.code.as_mut().unwrap().outgoing = 1;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.set(0, id).unwrap();
            f.run_with_engine(Some(&mut e)).unwrap();
            id = f.get(0).unwrap();
        }
    }
    #[test]
    fn dex_current_thread_returns_the_managed_peer_for_both_static_forms() {
        let mut e = crate::Engine::new().unwrap();
        let peer = crate::jni::start_main(&mut e).unwrap();
        let source = bootstrap_method_source(
            "Ljava/lang/Thread;",
            "currentThread",
            "Ljava/lang/Thread;",
            "L",
        );
        for opcode in [0x0071, 0x0077] {
            let m = method(1, &[opcode, 0, 0, 0x000c, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.run_with_engine(Some(&mut e)).unwrap();
            assert_eq!(f.get(0).unwrap(), Register::Reference(peer));
        }
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn dex_access_context_calls_return_distinct_objects_without_jni_ids() {
        let mut e = crate::Engine::new().unwrap();
        let source = bootstrap_method_source(
            "Ljava/security/AccessController;",
            "getContext",
            "Ljava/security/AccessControlContext;",
            "L",
        );
        let mut previous = 0;
        for opcode in [0x0071, 0x0077] {
            let m = method(1, &[opcode, 0, 0, 0x000c, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.run_with_engine(Some(&mut e)).unwrap();
            let Register::Reference(id) = f.get(0).unwrap() else {
                panic!("expected context")
            };
            assert_ne!(id, previous);
            assert_eq!(
                e.java_instances.values[&id].class,
                "java/security/AccessControlContext"
            );
            previous = id;
        }
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn cached_service_is_resolved_per_context_and_never_invented() {
        use crate::java::{application::context_fixture, arrays, bootstrap, values::Value};
        let (mut e, _, _, _, _, ctx) = context_fixture();
        let app = bootstrap::new_default(
            &mut e,
            "android/app/Application",
            "Landroid/app/Application;",
        )
        .unwrap();
        e.attach_application_context(app, ctx).unwrap();
        let key = e.new_string("fixture").unwrap();
        let source = bootstrap_method_source(
            "Landroid/content/Context;",
            "getSystemService",
            "Ljava/lang/Object;",
            "LL",
        );
        let mut m = ordinary(
            "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/Object;",
            2,
            2,
            &[0x206e, 0, 0x10, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 2;
        let run = |e: &mut crate::Engine, id| {
            execute_static(
                "java/lang/Object",
                &m,
                Some(&source),
                &[Register::Reference(id), Register::Reference(key)],
                Some(e),
            )
        };
        assert!(
            matches!(run(&mut e,app),Err(Error::JavaLinkingUnavailable(s)) if s=="unknown system service cache binding")
        );
        assert!(e.bind_cached_service_index("fixture", -1).is_err());
        e.bind_cached_service_index("fixture", 0).unwrap();
        assert!(e.bind_cached_service_index("other", 0).is_err());
        assert!(e.bind_cached_service_index("fixture", 1).is_err());
        assert!(
            matches!(run(&mut e,ctx),Err(Error::JavaLinkingUnavailable(s)) if s=="system service requires initialization")
        );
        let Value::Reference(cache) = e.java_instances.values[&ctx].fields[&(
            "android/app/ContextImpl".into(),
            "mServiceCache".into(),
            "[Ljava/lang/Object;".into(),
        )] else {
            panic!()
        };
        for object in [app, ctx] {
            arrays::put_reference(&mut e, cache, 0, object).unwrap();
            for receiver in [ctx, app] {
                assert_eq!(run(&mut e, receiver).unwrap(), Returned::Reference(object));
            }
        }
    }
    #[test]
    fn package_manager_dispatches_from_context_to_impl() {
        use crate::java::{application::context_fixture, bootstrap};
        let (mut e, _, _, _, _, ctx) = context_fixture();
        let app = bootstrap::new_default(
            &mut e,
            "android/app/Application",
            "Landroid/app/Application;",
        )
        .unwrap();
        e.attach_application_context(app, ctx).unwrap();
        let source = bootstrap_method_source(
            "Landroid/content/Context;",
            "getPackageManager",
            "Landroid/content/pm/PackageManager;",
            "L",
        );
        let mut m = ordinary(
            "(Landroid/content/Context;)Landroid/content/pm/PackageManager;",
            1,
            1,
            &[0x106e, 0, 0, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 1;
        let mut ids = std::collections::HashSet::new();
        for id in [ctx, app] {
            let Returned::Reference(pm) = execute_static(
                "java/lang/Object",
                &m,
                Some(&source),
                &[Register::Reference(id)],
                Some(&mut e),
            )
            .unwrap() else {
                panic!()
            };
            assert_ne!(pm, 0);
            assert_eq!(
                e.java_instances.values[&pm].class,
                "android/app/ApplicationPackageManager"
            );
            ids.insert(pm);
        }
        assert_eq!(ids.len(), 1);
    }

    #[test]
    fn application_info_follows_attached_wrapper_and_keeps_identity() {
        use crate::java::{application::context_fixture, bootstrap, values::Value};
        let (mut e, _, pkg, _, _, ctx) = context_fixture();
        let Value::Reference(info) = e.java_instances.values[&pkg].fields[&(
            "android/app/LoadedApk".into(),
            "mApplicationInfo".into(),
            "Landroid/content/pm/ApplicationInfo;".into(),
        )] else {
            panic!()
        };
        assert_ne!(info, 0);
        let app = bootstrap::new_default(
            &mut e,
            "android/app/Application",
            "Landroid/app/Application;",
        )
        .unwrap();
        let source = bootstrap_method_source(
            "Landroid/content/Context;",
            "getApplicationInfo",
            "Landroid/content/pm/ApplicationInfo;",
            "L",
        );
        let mut m = ordinary(
            "(Landroid/content/Context;)Landroid/content/pm/ApplicationInfo;",
            1,
            1,
            &[0x106e, 0, 0, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 1;
        let run = |e: &mut crate::Engine, id| {
            execute_static(
                "java/lang/Object",
                &m,
                Some(&source),
                &[Register::Reference(id)],
                Some(e),
            )
        };
        assert!(matches!(
            run(&mut e, app),
            Err(Error::UncaughtJavaException { .. })
        ));
        e.attach_application_context(app, ctx).unwrap();
        for id in [ctx, app] {
            assert_eq!(run(&mut e, id).unwrap(), Returned::Reference(info));
        }
    }

    #[test]
    fn linked_map_inherited_put_shares_entries_with_map_dispatch() {
        use crate::java::bootstrap::new_default;
        let mut e = crate::Engine::new().unwrap();
        let map = new_default(
            &mut e,
            "java/util/LinkedHashMap",
            "Ljava/util/LinkedHashMap;",
        )
        .unwrap();
        let key = e.new_string("key").unwrap();
        let equal = e.new_string("key").unwrap();
        let val = e.new_string("value").unwrap();
        let mut put = |owner, op, operand, k, v| {
            let src = bootstrap_method_source(owner, "put", "Ljava/lang/Object;", "LLL");
            let mut m = ordinary(
                "(Ljava/util/LinkedHashMap;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                3,
                3,
                &[op, 0, operand, 0x000c, 0x0011],
            );
            m.code.as_mut().unwrap().outgoing = 3;
            execute_static(
                "java/lang/Object",
                &m,
                Some(&src),
                &[map, k, v].map(Register::Reference),
                Some(&mut e),
            )
            .unwrap()
        };
        let linked = "Ljava/util/LinkedHashMap;";
        assert_eq!(put(linked, 0x306e, 0x210, key, val), Returned::Reference(0));
        assert_eq!(
            put("Ljava/util/Map;", 0x0378, 0, equal, key),
            Returned::Reference(val)
        );
        assert_eq!(put(linked, 0x0374, 0, key, 0), Returned::Reference(key));
    }

    #[test]
    fn map_interface_resolves_ordinary_and_range_invocations() {
        use crate::java::bootstrap::new_default;
        let mut e = crate::Engine::new().unwrap();
        let map = new_default(&mut e, "java/util/HashMap", "Ljava/util/HashMap;").unwrap();
        let key = e.new_string("key").unwrap();
        let val = e.new_string("value").unwrap();
        let get = bootstrap_method_source("Ljava/util/Map;", "get", "Ljava/lang/Object;", "LL");
        let put = bootstrap_method_source("Ljava/util/Map;", "put", "Ljava/lang/Object;", "LLL");
        let run = |e: &mut crate::Engine, receiver, write: bool| {
            let (sig, ins, ops, src) = if write {
                (
                    "(Ljava/util/Map;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    3,
                    [0x0378, 0, 0, 0x000c, 0x0011],
                    &put,
                )
            } else {
                (
                    "(Ljava/util/Map;Ljava/lang/Object;)Ljava/lang/Object;",
                    2,
                    [0x2072, 0, 0x10, 0x000c, 0x0011],
                    &get,
                )
            };
            let mut m = ordinary(sig, ins, ins, &ops);
            m.code.as_mut().unwrap().outgoing = ins;
            let args = [
                Register::Reference(receiver),
                Register::Reference(key),
                Register::Reference(val),
            ];
            execute_static(
                "java/lang/Object",
                &m,
                Some(src),
                &args[..usize::from(ins)],
                Some(e),
            )
        };
        assert_eq!(run(&mut e, map, true).unwrap(), Returned::Reference(0));
        assert_eq!(run(&mut e, map, false).unwrap(), Returned::Reference(val));
        assert_eq!(run(&mut e, map, true).unwrap(), Returned::Reference(val));
        assert!(run(&mut e, key, false).is_err());
        assert!(matches!(
            run(&mut e, 0, false),
            Err(Error::UncaughtJavaException { .. })
        ));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn synchronized_list_real_dex_interface_sequence() {
        let mut e = crate::Engine::new().unwrap();
        let ctor = droidvm_apk::dex::MemberReference {
            owner: "Ljava/util/ArrayList;".into(),
            name: "<init>".into(),
            descriptor: "(I)V".into(),
        };
        let list =
            crate::java::instances::allocate(&mut e, "java/util/ArrayList", &ctor.owner).unwrap();
        assert!(crate::java::constructors::invoke_with_int(&mut e, &ctor, list, 8).unwrap());
        let Returned::Reference(wrapper) =
            synchronized_list::factory(&mut e, &[Register::Reference(list)]).unwrap()
        else {
            panic!()
        };
        let item = e.new_string("listener").unwrap();
        let call = |e: &mut crate::Engine,
                    owner: &str,
                    name: &str,
                    ret: &str,
                    receiver: u64,
                    arg: Option<u64>| {
            let shorty = if arg.is_some() {
                format!("{}L", if ret == "Z" { "Z" } else { "L" })
            } else {
                (if ret == "Z" {
                    "Z"
                } else if ret == "V" {
                    "V"
                } else {
                    "L"
                })
                .to_string()
            };
            let source = bootstrap_method_source(owner, name, ret, &shorty);
            let mut code = vec![
                if arg.is_some() { 0x2072 } else { 0x1072 },
                0,
                if arg.is_some() { 0x10 } else { 0 },
            ];
            if ret == "V" {
                code.push(0x000e);
            } else {
                code.extend_from_slice(&[
                    if ret == "Z" { 0x000a } else { 0x000c },
                    if ret == "Z" { 0x000f } else { 0x0011 },
                ]);
            }
            let descriptor = format!(
                "({owner}{}){ret}",
                if arg.is_some() {
                    "Ljava/lang/Object;"
                } else {
                    ""
                }
            );
            let count = if arg.is_some() { 2 } else { 1 };
            let mut method = ordinary(&descriptor, count, count, &code);
            method.code.as_mut().unwrap().outgoing = count;
            let mut args = vec![Register::Reference(receiver)];
            if let Some(v) = arg {
                args.push(Register::Reference(v));
            }
            execute_static("java/lang/Object", &method, Some(&source), &args, Some(e))
        };
        assert_eq!(
            call(
                &mut e,
                "Ljava/util/List;",
                "contains",
                "Z",
                wrapper,
                Some(item)
            )
            .unwrap(),
            Returned::Word(0)
        );
        assert_eq!(
            call(&mut e, "Ljava/util/List;", "add", "Z", wrapper, Some(item)).unwrap(),
            Returned::Word(1)
        );
        assert_eq!(
            call(
                &mut e,
                "Ljava/util/List;",
                "contains",
                "Z",
                wrapper,
                Some(item)
            )
            .unwrap(),
            Returned::Word(1)
        );
        let Returned::Reference(it) = call(
            &mut e,
            "Ljava/util/List;",
            "iterator",
            "Ljava/util/Iterator;",
            wrapper,
            None,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(
            call(&mut e, "Ljava/util/Iterator;", "hasNext", "Z", it, None).unwrap(),
            Returned::Word(1)
        );
        assert_eq!(
            call(
                &mut e,
                "Ljava/util/Iterator;",
                "next",
                "Ljava/lang/Object;",
                it,
                None
            )
            .unwrap(),
            Returned::Reference(item)
        );
        assert_eq!(
            call(&mut e, "Ljava/util/Iterator;", "hasNext", "Z", it, None).unwrap(),
            Returned::Word(0)
        );
        assert!(call(
            &mut e,
            "Ljava/util/Iterator;",
            "next",
            "Ljava/lang/Object;",
            it,
            None
        )
        .is_err());
        call(&mut e, "Ljava/util/List;", "clear", "V", wrapper, None).unwrap();
        assert_eq!(
            call(
                &mut e,
                "Ljava/util/List;",
                "contains",
                "Z",
                wrapper,
                Some(item)
            )
            .unwrap(),
            Returned::Word(0)
        );
        assert!(call(
            &mut e,
            "Ljava/util/Iterator;",
            "next",
            "Ljava/lang/Object;",
            it,
            None
        )
        .is_err());
    }
    #[test]
    fn list_add_matches_platform_probe() {
        use crate::java::array_list;
        let mut e = crate::Engine::new().unwrap();
        let main = crate::jni::start_main(&mut e).unwrap();
        for (owner, op, regs) in [
            ("Ljava/util/List;", 0x2072, 0x10),
            ("Ljava/util/List;", 0x0278, 0),
            ("Ljava/util/ArrayList;", 0x206e, 0x10),
        ] {
            let source = bootstrap_method_source(owner, "add", "Z", "ZL");
            let mut method = ordinary(
                &format!("({owner}Ljava/lang/Object;)Z"),
                2,
                2,
                &[op, 0, regs, 0x000a, 0x000f],
            );
            method.code.as_mut().unwrap().outgoing = 2;
            let list = array_list::new(&mut e).unwrap();
            let run = |e: &mut crate::Engine, receiver, item| {
                execute_static(
                    "java/lang/Object",
                    &method,
                    Some(&source),
                    &[Register::Reference(receiver), Register::Reference(item)],
                    Some(e),
                )
            };
            let mut expected = vec![];
            for i in 0..24 {
                let item = if i % 3 == 0 { 0 } else { main };
                assert_eq!(run(&mut e, list, item).unwrap(), Returned::Word(1));
                expected.push(item);
            }
            let result = run(&mut e, 0, main);
            let Err(Error::UncaughtJavaException { object }) = result else {
                panic!("expected guest exception, got {result:?}")
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/NullPointerException"
            );
            assert_eq!(array_list::contents(&e, list).unwrap(), expected);
        }
    }

    #[test]
    fn dex_concurrent_map_put_get_interoperate_with_jni() {
        use super::file_jni_tests::{call, method as jni_method};
        use crate::java::{
            bootstrap::{concurrent_map::tests::fixture, new_default},
            boxed,
        };
        let mut e = fixture();
        crate::jni::install_jvm(&mut e).unwrap();
        let map = new_default(
            &mut e,
            "java/util/concurrent/ConcurrentHashMap",
            "Ljava/util/concurrent/ConcurrentHashMap;",
        )
        .unwrap();
        let key = boxed::new_integer(&mut e, 5).unwrap();
        let first = e.new_string("dex").unwrap();
        let second = e.new_string("jni").unwrap();
        let put_source = bootstrap_method_source(
            "Ljava/util/concurrent/ConcurrentHashMap;",
            "put",
            "Ljava/lang/Object;",
            "LLL",
        );
        let get_source = bootstrap_method_source(
            "Ljava/util/concurrent/ConcurrentHashMap;",
            "get",
            "Ljava/lang/Object;",
            "LL",
        );
        let mut put = ordinary(
            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            3,
            3,
            &[0x306e, 0, 0x0210, 0x000c, 0x0011],
        );
        put.code.as_mut().unwrap().outgoing = 3;
        let mut get = ordinary(
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            2,
            2,
            &[0x206e, 0, 0x0010, 0x000c, 0x0011],
        );
        get.code.as_mut().unwrap().outgoing = 2;
        let args = [
            Register::Reference(map),
            Register::Reference(key),
            Register::Reference(first),
        ];
        assert!(matches!(
            execute_static(
                "java/lang/Object",
                &put,
                Some(&put_source),
                &args,
                Some(&mut e)
            )
            .unwrap(),
            Returned::Reference(0)
        ));
        let mirror = e
            .intern_class("java/util/concurrent/ConcurrentHashMap")
            .unwrap();
        let class = call(&mut e, 21, &[mirror]);
        let receiver = call(&mut e, 21, &[map]);
        let k = call(&mut e, 21, &[key]);
        let v = call(&mut e, 21, &[second]);
        let original = call(&mut e, 21, &[first]);
        let get_id = jni_method(
            &mut e,
            class,
            "get",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let put_id = jni_method(
            &mut e,
            class,
            "put",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let found = call(&mut e, 34, &[receiver, get_id, k]);
        assert_eq!(call(&mut e, 24, &[found, original]), 1);
        let old = call(&mut e, 34, &[receiver, put_id, k, v]);
        assert_eq!(call(&mut e, 24, &[old, original]), 1);
        assert!(
            matches!(execute_static("java/lang/Object",&get,Some(&get_source),&args[..2],Some(&mut e)).unwrap(),
            Returned::Reference(id) if id == second)
        );
    }

    fn bootstrap_parameter(owner: &str, name: &str, shorty: &str) -> &'static str {
        match shorty {
            "LLL" if name == "instantiateClassLoader" => "Landroid/content/pm/ApplicationInfo;",
            "LL" if matches!(name, "getSystemService" | "getDatabasePath") => "Ljava/lang/String;",
            "VL" if owner == "Landroid/os/Handler;" && name == "dispatchMessage" => {
                "Landroid/os/Message;"
            }
            "VL" if owner == "Landroid/os/Handler;" => "Landroid/os/Looper;",
            "VL" if owner == "Ljava/lang/Thread;" => "Ljava/lang/Runnable;",
            "VL" if name == "onConfigure" => "Landroid/database/sqlite/SQLiteDatabase;",
            "VL" if name == "attachBaseContext" => "Landroid/content/Context;",
            "VZ" => "Z",
            "ZC" => "C",
            "ZJ" => "J",
            "ZL" if name == "addAll" => "Ljava/util/Collection;",
            "ZL" if matches!(name, "add" | "contains") => "Ljava/lang/Object;",
            "ZLL" if name == "compareAndSet" => "Ljava/lang/Object;",
            "ZL" if owner == "Landroid/text/TextUtils;" => "Ljava/lang/CharSequence;",
            _ => "I",
        }
    }

    pub(super) fn bootstrap_method_source(
        owner: &str,
        name: &str,
        result: &str,
        shorty: &str,
    ) -> super::super::source::Source {
        let mut bytes = super::super::tests::minimal_dex();
        let mut pointers: Vec<u32> = (0..4)
            .map(|index| {
                u32::from_le_bytes(bytes[112 + index * 4..116 + index * 4].try_into().unwrap())
            })
            .collect();
        let mut strings = vec![(0, owner), (2, result), (3, name), (4, shorty)];
        // Type 1 holds a primitive or the CharSequence parameter for TextUtils.
        if shorty.len() > 1 {
            strings.push((1, bootstrap_parameter(owner, name, shorty)));
        }
        for (index, text) in strings {
            let offset = bytes.len() as u32;
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
            if index == 4 {
                pointers.push(offset);
            } else {
                pointers[index] = offset;
            }
        }
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        let offset = bytes.len() as u32;
        for pointer in pointers {
            bytes.extend_from_slice(&pointer.to_le_bytes());
        }
        bytes[56..60].copy_from_slice(&5_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&offset.to_le_bytes());
        bytes[140..144].copy_from_slice(&4_u32.to_le_bytes());
        if shorty.len() > 1 {
            let offset = bytes.len() as u32;
            bytes[148..152].copy_from_slice(&offset.to_le_bytes());
            bytes.extend_from_slice(&((shorty.len() - 1) as u32).to_le_bytes());
            for (position, kind) in shorty.bytes().skip(1).enumerate() {
                let index = match kind {
                    b'L' if name == "unmodifiableMap" => 2,
                    b'L' if name == "instantiateClassLoader" => {
                        if position == 0 {
                            2
                        } else {
                            1
                        }
                    }
                    b'L' if matches!(
                        owner,
                        "Ljava/util/Map;"
                            | "Ljava/util/LinkedHashMap;"
                            | "Ljava/util/concurrent/ConcurrentHashMap;"
                    ) =>
                    {
                        2
                    }
                    b'L' if matches!(
                        name,
                        "add" | "contains" | "getSystemService" | "getDatabasePath"
                    ) =>
                    {
                        1
                    }
                    b'L' if matches!(owner, "Landroid/os/Handler;" | "Ljava/lang/Thread;") => 1,
                    b'L' if matches!(name, "attachBaseContext" | "onConfigure") => 1,
                    b'L' if owner == "Landroid/text/TextUtils;" && shorty == "ZL" => 1_u16,
                    b'L' if name == "compareAndSet" => 1,
                    b'L' if name == "addAll" => 1,
                    b'L' => 0_u16,
                    b'I' | b'Z' | b'C' | b'J' => 1,
                    _ => panic!("unexpected fixture parameter"),
                };
                bytes.extend_from_slice(&index.to_le_bytes());
            }
        }
        bytes[96..104].fill(0); // external boot declaration
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        super::super::source::Source::from_bytes("virtual.dex".into(), bytes).unwrap()
    }
    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn dex_static_clock_calls_return_wide_values_without_jni_ids() {
        let mut e = crate::Engine::new().unwrap();
        e.configure_clock(
            std::time::Duration::ZERO,
            std::time::Duration::from_nanos(17_321_123),
        )
        .unwrap();
        for (name, expected) in [
            ("uptimeMillis", 17),
            ("uptimeNanos", 17_321_123),
            ("elapsedRealtime", 17),
            ("elapsedRealtimeNanos", 17_321_123),
        ] {
            let source = bootstrap_method_source("Landroid/os/SystemClock;", name, "J", "J");
            for opcode in [0x0071, 0x0077] {
                let m = method(2, &[opcode, 0, 0, 0x000b, 0x0e]);
                let mut f = frame(&m);
                f.source = Some(SourceRef::Borrowed(&source));
                f.run_with_engine(Some(&mut e)).unwrap();
                assert_eq!(f.wide(0).unwrap(), expected, "{name} {opcode:#x}");
            }
        }
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn dex_database_and_activity_tracing_require_independent_guest_inputs() {
        let source = bootstrap_method_source("Landroid/os/Trace;", "isTagEnabled", "Z", "ZJ");
        for (opcode, packed, enabled) in [(0x2071, 0x10, true), (0x0277, 0, false)] {
            let mut e = crate::Engine::new().unwrap();
            let mut m = ordinary("(J)Z", 2, 2, &[opcode, 0, packed, 0x000a, 0x000f]);
            m.code.as_mut().unwrap().outgoing = 2;
            let query = |e: &mut crate::Engine, tag| {
                execute_static(
                    "java/lang/Object",
                    &m,
                    Some(&source),
                    &[Register::Word(tag), Register::Word(0)],
                    Some(e),
                )
            };
            e.configure_app_trace_enabled(!enabled).unwrap();
            assert!(matches!(
                query(&mut e, 1 << 20),
                Err(crate::Error::DeviceProfile(_))
            ));
            e.configure_database_trace_enabled(enabled).unwrap();
            assert!(e.configure_database_trace_enabled(!enabled).is_err());
            assert!(matches!(
                query(&mut e, 1 << 6),
                Err(crate::Error::DeviceProfile(_))
            ));
            e.configure_activity_manager_trace_enabled(enabled).unwrap();
            assert!(e
                .configure_activity_manager_trace_enabled(!enabled)
                .is_err());
            for (tag, expected) in [(1 << 6, enabled), (1 << 20, enabled), (1 << 12, !enabled)] {
                assert!(
                    matches!(query(&mut e, tag).unwrap(), Returned::Word(v) if v == u32::from(expected))
                );
            }
            assert!(matches!(
                query(&mut e, (1 << 20) | (1 << 12)),
                Err(crate::Error::JavaLinkingUnavailable(_))
            ));
        }
    }

    #[test]
    fn dex_compares_string_regions_with_packed_and_range_registers() {
        use Register::{Reference, Word};
        let mut e = crate::Engine::new().unwrap();
        let text = Reference(e.new_utf16_string(&[0xd83e, 0xdd80, 0, 98]).unwrap());
        let tail = Reference(e.new_utf16_string(&[0xdd80, 0, 98]).unwrap());
        for (name, shorty, args, expected) in [
            ("startsWith", "ZL", vec![text, tail], 0),
            ("endsWith", "ZL", vec![text, tail], 1),
            ("startsWith", "ZLI", vec![text, tail, Word(1)], 1),
            ("startsWith", "ZLI", vec![text, tail, Word(u32::MAX)], 0),
            (
                "regionMatches",
                "ZILII",
                vec![text, Word(1), tail, Word(0), Word(3)],
                1,
            ),
            (
                "regionMatches",
                "ZILII",
                vec![text, Word(1), tail, Word(0), Word(4)],
                0,
            ),
            (
                "regionMatches",
                "ZILII",
                vec![text, Word(u32::MAX), Word(0), Word(0), Word(1)],
                0,
            ),
        ] {
            let source = string_method_source(name, "Z", shorty);
            let count = args.len() as u16;
            let (g, packed) = match count {
                2 => (0, 0x0010),
                3 => (0, 0x0210),
                5 => (4, 0x3210),
                _ => unreachable!(),
            };
            for (opcode, words) in [
                ((count << 12) | (g << 8) | 0x6e, packed),
                ((count << 8) | 0x74, 0),
            ] {
                let mut m = method(6, &[opcode, 0, words, 0x050a, 0x0e]);
                m.code.as_mut().unwrap().outgoing = count;
                let mut f = frame(&m);
                f.source = Some(SourceRef::Borrowed(&source));
                f.registers[..args.len()].copy_from_slice(&args);
                f.run_with_engine(Some(&mut e)).unwrap();
                assert_eq!(f.get(5).unwrap(), Word(expected), "{name} {opcode:#x}");
            }
        }
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn dex_virtual_forms_return_typed_string_hash_length_and_emptiness() {
        let mut e = crate::Engine::new().unwrap();
        let object = e.new_utf16_string(&[0xd83d, 0xde00]).unwrap();
        for (name, ty, expected) in [
            ("length", "I", 2),
            ("hashCode", "I", 0x001b_0d63),
            ("isEmpty", "Z", 0),
        ] {
            let source = string_method_source(name, ty, ty);
            for opcode in [0x106e, 0x0174] {
                let mut m = method(2, &[opcode, 0, 0, 0x010a, 0x0e]);
                m.code.as_mut().unwrap().outgoing = 1;
                let mut f = frame(&m);
                f.source = Some(SourceRef::Borrowed(&source));
                f.registers[0] = Register::Reference(object);
                f.run_with_engine(Some(&mut e)).unwrap();
                assert_eq!(f.get(1).unwrap(), Register::Word(expected));
            }
        }
        assert!(e.java_methods.ids.is_empty());
        assert_eq!(
            e.java_methods.classes["java/lang/String"].state,
            super::super::classes::State::Uninitialized
        );
    }
    #[test]
    fn both_virtual_forms_call_the_declared_string_native_and_deliver_real_char_array_contents() {
        let source = string_native_source("toCharArray");
        let mut engine = crate::Engine::new().unwrap();
        let units = [0, 0xff, 0xd800, 65, 0xdfff];
        let string = engine.intern_utf16_string(&units).unwrap();
        for instruction in [0x106e, 0x0174] {
            let mut m = method(3, &[instruction, 0, 0, 0x010c, 0x0e]);
            m.code.as_mut().unwrap().outgoing = 1;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = Register::Reference(string);
            f.run_with_engine(Some(&mut engine)).unwrap();
            assert_eq!(f.get(0).unwrap(), Register::Reference(string));
            let Register::Reference(array) = f.get(1).unwrap() else {
                panic!("array result required")
            };
            for (index, &unit) in units.iter().enumerate() {
                assert_eq!(
                    super::super::arrays::get_char(&engine, array, index as i32).unwrap(),
                    unit
                );
            }
            assert_eq!(
                super::super::arrays::length(&engine, array).unwrap(),
                units.len()
            );
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            super::super::classes::State::Uninitialized
        );
    }
    #[test]
    fn null_virtual_receiver_delivers_a_guest_exception_after_resolution() {
        let source = string_native_source("toCharArray");
        let mut e = crate::Engine::new().unwrap();
        for receiver in [Register::Reference(0), Register::Word(0)] {
            let mut m = method(1, &[0x106e, 0, 0, 0x0e]);
            m.code.as_mut().unwrap().outgoing = 1;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = receiver;
            f.class = "java/lang/Object".into();
            let result = execute_entry(f, Some(&mut e));
            let Err(Error::UncaughtJavaException { object }) = result else {
                panic!("expected guest exception, got {result:?}")
            };
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.class, "java/lang/NullPointerException");
            let crate::java::values::Value::Reference(id) = instance.fields[&(
                "java/lang/Throwable".into(),
                "detailMessage".into(),
                "Ljava/lang/String;".into(),
            )] else {
                panic!()
            };
            assert_eq!(String::from_utf16(&crate::strings::contents(&e,id).unwrap()).unwrap(),"Attempt to invoke virtual method 'char[] java.lang.String.toCharArray()' on a null object reference");
        }
    }
    #[test]
    fn virtual_call_invalid_operands_and_unknown_methods_are_explicit_failures() {
        let source = string_native_source("toCharArray");
        let mut engine = crate::Engine::new().unwrap();
        let string = engine.new_utf16_string(&[65]).unwrap();
        for (instruction, packed, receiver, outgoing) in [
            (0x606e, 0, Register::Reference(string), 6),
            (0x006e, 0, Register::Reference(string), 1),
            (0x206e, 0x10, Register::Reference(string), 2),
            (0x0174, 3, Register::Reference(string), 1),
            (0x106e, 0, Register::Word(9), 1),
            (0x106e, 0, Register::Reference(string), 0),
        ] {
            let mut m = method(3, &[instruction, 0, packed, 0x010c, 0x0e]);
            m.code.as_mut().unwrap().outgoing = outgoing;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.registers[0] = receiver;
            f.registers[1] = Register::Word(123);
            let cursor = engine.objects.next;
            assert!(f.run_with_engine(Some(&mut engine)).is_err());
            assert_eq!(f.get(1).unwrap(), Register::Word(123));
            assert_eq!(engine.objects.next, cursor);
        }
        let unknown = string_native_source("other");
        let mut m = method(1, &[0x106e, 0, 0, 0x0e]);
        m.code.as_mut().unwrap().outgoing = 1;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&unknown));
        f.registers[0] = Register::Reference(string);
        assert!(
            matches!(f.run_with_engine(Some(&mut engine)),Err(Error::JavaInvocationUnavailable { method,.. }) if method=="other")
        );
    }
    #[test]
    fn const_class_uses_file_local_type_indices_without_initializing_the_target() {
        let mut engine = crate::Engine::new().unwrap();
        for descriptor in ["I", "[I", "Ljava/lang/Object;", "[[Ljava/lang/String;"] {
            let source = invocation_source(descriptor);
            let m = method(1, &[0x001c, 3, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.run_with_engine(Some(&mut engine)).unwrap();
            let expected =
                super::super::types::resolve(&mut engine, "Example", descriptor).unwrap();
            assert_eq!(f.get(0).unwrap(), Register::Reference(expected));
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/Object"].state,
            super::super::classes::State::Uninitialized
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            super::super::classes::State::Uninitialized
        );
        assert!(engine.java_methods.ids.is_empty());
    }
    #[test]
    fn const_class_bad_encoding_destination_source_or_void_type_never_publishes_a_result() {
        let source = invocation_source("I");
        let void_source = invocation_source("V");
        let mut engine = crate::Engine::new().unwrap();
        for (source, units) in [
            (Some(&source), vec![0x001c]),
            (Some(&source), vec![0x011c, 3, 0x0e]),
            (Some(&source), vec![0x001c, 9, 0x0e]),
            (None, vec![0x001c, 3, 0x0e]),
            (Some(&void_source), vec![0x001c, 3, 0x0e]),
        ] {
            let m = method(1, &units);
            let mut f = frame(&m);
            f.source = source.map(SourceRef::Borrowed);
            f.registers[0] = Register::Word(99);
            let cursor = engine.objects.next;
            assert!(matches!(
                f.run_with_engine(Some(&mut engine)),
                Err(Error::InvalidJavaBytecode { .. })
            ));
            assert_eq!(f.get(0).unwrap(), Register::Word(99));
            assert_eq!(engine.objects.next, cursor);
        }
        assert!(engine.java_methods.primitive_classes.is_empty());
    }
    fn string_literal_source(
        entry: &str,
        index: usize,
        encoded: &[u8],
        length: u8,
    ) -> super::super::source::Source {
        let mut bytes = super::super::tests::minimal_dex();
        let literal = bytes.len() as u32;
        bytes.push(length);
        bytes.extend_from_slice(encoded);
        bytes.push(0);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        let table = bytes.len() as u32;
        let old = bytes[112..128].to_vec();
        bytes.extend_from_slice(&old);
        let default = u32::from_le_bytes(old[0..4].try_into().unwrap());
        for position in 4..=index {
            bytes.extend_from_slice(
                &if position == index { literal } else { default }.to_le_bytes(),
            );
        }
        bytes[56..60].copy_from_slice(&u32::try_from(index + 1).unwrap().to_le_bytes());
        bytes[60..64].copy_from_slice(&table.to_le_bytes());
        let size = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&size.to_le_bytes());
        super::super::source::Source::from_bytes(entry.into(), bytes).unwrap()
    }
    #[test]
    fn const_string_forms_preserve_utf16_and_share_vm_literals_across_dex_files() {
        let mut engine = crate::Engine::new().unwrap();
        for units in [
            vec![],
            vec![65, 0, 0xd83d, 0xde00, 0xd800, 66, 0xdfff],
            vec![0xfffd],
        ] {
            let encoded = droidvm_apk::mutf8::encode(&units);
            let ordinary_source =
                string_literal_source("classes.dex", 4, &encoded, units.len() as u8);
            let jumbo_source =
                string_literal_source("classes2.dex", 65536, &encoded, units.len() as u8);
            let mut references = vec![];
            for (source, code) in [
                (&ordinary_source, vec![0x001a, 4, 0x0e]),
                (&jumbo_source, vec![0x001b, 0, 1, 0x0e]),
            ] {
                let m = method(1, &code);
                let mut f = frame(&m);
                f.source = Some(SourceRef::Borrowed(source));
                f.run_with_engine(Some(&mut engine)).unwrap();
                let Register::Reference(object) = f.get(0).unwrap() else {
                    panic!("String reference required")
                };
                assert!(crate::strings::is_string(&engine, object));
                assert_eq!(object, engine.intern_utf16_string(&units).unwrap());
                references.push(object);
            }
            assert_eq!(references[0], references[1]);
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            super::super::classes::State::Uninitialized
        );
        assert!(engine.java_methods.ids.is_empty());
        assert_ne!(
            engine.intern_utf16_string(&[0xd800]).unwrap(),
            engine.intern_utf16_string(&[0xfffd]).unwrap()
        );
    }
    #[test]
    fn const_string_checks_source_indices_registers_and_mutf8_before_publishing() {
        let good = string_literal_source("classes.dex", 4, b"A", 1);
        let invalid = string_literal_source("bad.dex", 4, &[0xc0, 0xaf], 1);
        let wrong_length = string_literal_source("length.dex", 4, b"A", 2);
        let mut engine = crate::Engine::new().unwrap();
        for (source, registers, code) in [
            (Some(&good), 1, vec![0x001a, 5, 0x0e]),
            (Some(&good), 1, vec![0x001b, 0xffff, 0xffff, 0x0e]),
            (Some(&good), 1, vec![0x011a, 4, 0x0e]),
            (Some(&good), 1, vec![0x001b, 4]),
            (None, 1, vec![0x001a, 4, 0x0e]),
            (Some(&invalid), 1, vec![0x001a, 4, 0x0e]),
            (Some(&wrong_length), 1, vec![0x001a, 4, 0x0e]),
        ] {
            let m = method(registers, &code);
            let mut f = frame(&m);
            f.source = source.map(SourceRef::Borrowed);
            f.registers[0] = Register::Word(123);
            let cursor = engine.objects.next;
            assert!(matches!(
                f.run_with_engine(Some(&mut engine)),
                Err(Error::InvalidJavaBytecode { .. })
            ));
            assert_eq!(f.get(0).unwrap(), Register::Word(123));
            assert_eq!(engine.objects.next, cursor);
        }
    }
    #[test]
    fn const_string_resource_failure_preserves_destination_and_does_not_cache_a_bad_reference() {
        let source = string_literal_source("classes.dex", 4, b"B", 1);
        let m = method(1, &[0x001a, 4, 0x0e]);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Register::Word(7);
        let mut engine = crate::Engine::new().unwrap();
        let cursor = engine.objects.next;
        engine.objects.next = u64::MAX;
        assert!(f.run_with_engine(Some(&mut engine)).is_err());
        assert_eq!(engine.objects.next, u64::MAX);
        assert_eq!(f.get(0).unwrap(), Register::Word(7));
        engine.objects.next = cursor;
        f.run_with_engine(Some(&mut engine)).unwrap();
        let Register::Reference(object) = f.get(0).unwrap() else {
            panic!("String reference required")
        };
        assert!(crate::strings::is_string(&engine, object));
        assert_eq!(object, engine.intern_utf16_string(&[66]).unwrap());
        assert_eq!(object, cursor);
    }
    #[test]
    fn only_completed_execution_can_initialize_a_class() {
        let mut engine = crate::Engine::new().unwrap();
        let definition = droidvm_apk::dex::Class {
            name: "LExample;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![method(1, &[0x0012, 0x0e])],
        };
        engine.java_methods.classes.insert(
            "Example".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
        super::super::classes::initialize_engine(&mut engine, "Example", 1).unwrap();
        assert_eq!(
            engine.java_methods.classes["Example"].state,
            super::super::classes::State::Initialized
        );
        let m = method(0, &[0x0e]);
        execute_initializer("Example", &m).unwrap();
        let mut m = m;
        m.code.as_mut().unwrap().tries = 1;
        assert!(matches!(
            execute_initializer("Example", &m),
            Err(Error::JavaBytecodeExecutionUnavailable { .. })
        ));
    }
}
