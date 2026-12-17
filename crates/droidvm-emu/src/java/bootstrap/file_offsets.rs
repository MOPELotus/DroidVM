//! Android 16 ART, `mirror/object.h:75` (header size), `class_linker.cc:9494–9663`
//! (field layout) and `dex_file_verifier.cc:2712–2758,2844–2889` (ID order).
use crate::{Engine, Error};
const FILE: &str = "java/io/File";

pub(super) fn offsets(e: &Engine) -> Result<(u64, u64), Error> {
    Ok((
        super::art_offsets::offset(e, FILE, "path", "Ljava/lang/String;")?,
        super::art_offsets::offset(e, FILE, "prefixLength", "I")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use droidvm_apk::dex::Class;
    const OBJECT: &str = "java/lang/Object";
    use std::sync::Arc;

    fn definition<'a>(e: &'a mut Engine, name: &str) -> &'a mut Class {
        Arc::get_mut(&mut e.java_methods.classes.get_mut(name).unwrap().definition).unwrap()
    }

    #[test]
    fn offsets_follow_art_order_independently_of_source_order() {
        let mut e = Engine::new().unwrap();
        assert_eq!(offsets(&e).unwrap(), (12, 20));
        definition(&mut e, FILE).fields.reverse();
        assert_eq!(offsets(&e).unwrap(), (12, 20));
    }

    #[test]
    fn altered_field_or_superclass_layout_is_rejected() {
        let mut e = Engine::new().unwrap();
        definition(&mut e, FILE)
            .fields
            .retain(|f| f.name != "filePath");
        assert!(offsets(&e).is_err());
        let mut e = Engine::new().unwrap();
        definition(&mut e, FILE).parent = Some("Ljava/lang/String;".into());
        assert!(offsets(&e).is_err());
        let mut e = Engine::new().unwrap();
        definition(&mut e, OBJECT).fields[1].descriptor = "J".into();
        assert!(offsets(&e).is_err());
    }

    #[test]
    fn an_apk_source_cannot_supply_either_bootstrap_class() {
        use crate::java::{source::Source, tests::minimal_dex};
        let dex = Arc::new(Source::from_bytes("classes.dex".into(), minimal_dex()).unwrap());
        for name in [FILE, OBJECT] {
            let mut e = Engine::new().unwrap();
            e.java_methods.classes.get_mut(name).unwrap().source = Some(Arc::clone(&dex));
            assert!(offsets(&e).is_err());
        }
    }
}
