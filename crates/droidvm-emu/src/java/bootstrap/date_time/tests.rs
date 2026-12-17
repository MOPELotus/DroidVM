use super::*;
use sha2::{Digest, Sha256};
fn fixture() -> Engine {
    let mut e = super::super::concurrent_map::tests::fixture();
    crate::jni::start_main(&mut e).unwrap();
    e
}

#[test]
fn builtins_use_format_default_and_patterns_retain_the_explicit_locale() {
    let mut e = fixture();
    e.configure_java_format_locale("CHINA").unwrap();
    let china = e.java_format_locale().unwrap();
    let us = constant(&mut e, LOCALE, "US").unwrap();
    let id = e
        .new_numeric_date_time_formatter("MM-dd HH:mm:ss.SSS", us)
        .unwrap();
    assert_eq!(e.date_time_formatter_description(id).unwrap(),"Value(MonthOfYear,2)'-'Value(DayOfMonth,2)' 'Value(HourOfDay,2)':'Value(MinuteOfHour,2)':'Value(SecondOfMinute,2)'.'Fraction(NanoOfSecond,3,3)");
    let locale = |e: &Engine, id| {
        e.java_instances.values[&id].fields[&(FORMAT.into(), "locale".into(), LOCALE.into())]
            .clone()
    };
    assert_eq!(locale(&e, id), Value::Reference(us));
    let mut unique = std::collections::HashSet::new();
    let mut digest = Sha256::new();
    for &(name, _) in presets::PRESETS {
        let preset = constant(&mut e, FORMAT_TYPE, name).unwrap();
        assert_eq!(locale(&e, preset), Value::Reference(china));
        let description = e.date_time_formatter_description(preset).unwrap();
        digest.update(format!("{name}={description}\n"));
        assert!(unique.insert(description));
    }
    assert_eq!(unique.len(), 15);
    // OpenJDK 21.0.13.1: each public DateTimeFormatter field, in source
    // order, as UTF-8 fieldName=fieldValue.toString() followed by LF.
    assert_eq!(
        format!("{:x}", digest.finalize()),
        "02854aff08737f922d2666b7e62bacdf31e59241c63b8709ce9d02bc4bf2f4e1"
    );
    let nested = constant(&mut e, FORMAT_TYPE, "ISO_LOCAL_TIME").unwrap();
    assert_eq!(e.date_time_formatter_description(nested).unwrap(),"Value(HourOfDay,2)':'Value(MinuteOfHour,2)[':'Value(SecondOfMinute,2)[Fraction(NanoOfSecond,0,9,DecimalPoint)]]");
}

#[test]
fn unsupported_fields_and_missing_format_defaults_fail_closed() {
    let mut e = fixture();
    let us = constant(&mut e, LOCALE, "US").unwrap();
    assert!(matches!(
        e.new_numeric_date_time_formatter("M-d", us),
        Err(Error::JavaDateEnvironmentUnavailable(_))
    ));
    let mut e = fixture();
    e.configure_java_format_locale("US").unwrap();
    let us = e.java_format_locale().unwrap();
    let id = e.new_numeric_date_time_formatter("M-d", us).unwrap();
    assert_eq!(
        e.date_time_formatter_description(id).unwrap(),
        "Value(MonthOfYear)'-'Value(DayOfMonth)"
    );
    let before = e.java_methods.date_time_plans.len();
    for pattern in ["MMMM", "a", "YYY", "SSSSSSSSSS", "x", "HH[]"] {
        assert!(matches!(
            e.new_numeric_date_time_formatter(pattern, us),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
    assert_eq!(before, e.java_methods.date_time_plans.len());
    assert!(e.date_time_formatter_description(us).is_err());
}
