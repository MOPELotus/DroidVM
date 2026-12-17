//! Android 16 PackageItemInfo.java:192–205 and ApplicationInfo.java:2048–2122.
use super::{
    application::{stamp, ITEM},
    assign,
    class_value::construct,
    invalid, Construction, Value,
};
use crate::{strings, Engine, Error};
const INFO: &str = "android/content/pm/ApplicationInfo";

impl Engine {
    /// Run the Android 16 copy constructor on a completed base
    /// `ApplicationInfo`. A non-string label requires `CharSequence` dispatch.
    pub fn copy_application_info(&mut self, original: u64) -> Result<u64, Error> {
        let source = self
            .java_instances
            .values
            .get(&original)
            .filter(|obj| obj.class == INFO && obj.construction == Construction::Complete)
            .ok_or_else(|| invalid("expected completed ApplicationInfo"))?;
        let fields = source.fields.clone();
        construct(self, &[ITEM, INFO], |e, id, owner| {
            for ((class, name, ty), field) in &fields {
                if class != owner {
                    continue;
                }
                let value = match (owner, name.as_str(), field) {
                    (ITEM, "name" | "nonLocalizedLabel", Value::Reference(text)) if *text != 0 => {
                        let contents = strings::contents(e, *text)?;
                        Value::Reference(strings::trim(e, *text, &contents)?)
                    }
                    // These fields do not appear in the r1 copy constructor.
                    (INFO, "minAspectRatio" | "maxAspectRatio" | "mAppClassNamesByProcess", _) => {
                        continue
                    }
                    (INFO, "versionCode" | "createTimestamp", _) => continue,
                    (INFO, "longVersionCode", Value::Long(code)) => {
                        assign(e, id, INFO, "versionCode", "I", Value::Int(*code as i32))?;
                        field.clone()
                    }
                    _ => field.clone(),
                };
                assign(e, id, owner, name, ty, value)?;
            }
            if owner == INFO {
                stamp(e, id)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::new_default;
    const TEXT: &str = "Ljava/lang/String;";
    #[test]
    fn copy_trims_package_text_and_rederives_code_and_timestamp() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let original = new_default(&mut e, INFO, "Landroid/content/pm/ApplicationInfo;").unwrap();
        let name = e.new_utf16_string(&[0, 32, 0xd800, 0x00a0, 10]).unwrap();
        let label = e.new_string("label").unwrap();
        let package = e.new_string("example.app").unwrap();
        for (key, ty, value) in [
            ("name", TEXT, name),
            ("nonLocalizedLabel", "Ljava/lang/CharSequence;", label),
            ("packageName", TEXT, package),
        ] {
            assign(&mut e, original, ITEM, key, ty, Value::Reference(value)).unwrap();
        }
        for (key, ty, value) in [
            ("versionCode", "I", Value::Int(12)),
            ("longVersionCode", "J", Value::Long(0x0000_0003_ffff_fffe)),
            ("createTimestamp", "J", Value::Long(-1)),
            ("maxAspectRatio", "F", Value::FloatBits(2_f32.to_bits())),
        ] {
            assign(&mut e, original, INFO, key, ty, value).unwrap();
        }
        let copy = e.copy_application_info(original).unwrap();
        assert_ne!(copy, original);
        let field = |class: &str, key: &str, ty: &str| {
            e.java_instances.values[&copy].fields[&(class.into(), key.into(), ty.into())].clone()
        };
        assert_eq!(field(ITEM, "packageName", TEXT), Value::Reference(package));
        assert_eq!(
            field(ITEM, "nonLocalizedLabel", "Ljava/lang/CharSequence;"),
            Value::Reference(label)
        );
        let Value::Reference(trimmed) = field(ITEM, "name", TEXT) else {
            panic!()
        };
        assert_eq!(&*strings::contents(&e, trimmed).unwrap(), &[0xd800, 0x00a0]);
        assert_eq!(field(INFO, "versionCode", "I"), Value::Int(-2));
        assert_eq!(
            field(INFO, "longVersionCode", "J"),
            Value::Long(0x0000_0003_ffff_fffe)
        );
        assert_eq!(field(INFO, "maxAspectRatio", "F"), Value::FloatBits(0));
        assert!(matches!(field(INFO,"createTimestamp","J"),Value::Long(t) if t>=0));
        let blank = e.new_string("\t ").unwrap();
        assign(
            &mut e,
            original,
            ITEM,
            "name",
            TEXT,
            Value::Reference(blank),
        )
        .unwrap();
        let empty = e.intern_utf16_string(&[]).unwrap();
        let copy = e.copy_application_info(original).unwrap();
        let Value::Reference(trimmed) =
            e.java_instances.values[&copy].fields[&(ITEM.into(), "name".into(), TEXT.into())]
        else {
            panic!()
        };
        assert_ne!(trimmed, empty);
        assert!(strings::contents(&e, trimmed).unwrap().is_empty());
        assert!(e.copy_application_info(name).is_err());
        assert!(e.copy_application_info(0).is_err());
    }
}
