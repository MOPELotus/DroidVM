//! Android 16 SharedPreferencesImpl.java:367–381,413–481,551–568.
//! Each editor stages its own changes until publication.
pub(super) mod publish;
use super::{
    construct, reference, strings, unsupported, Construction, Engine, Error, Preference, Register,
    Returned,
};
use std::collections::HashMap;

pub(super) const INTERFACE: &str = "android/content/SharedPreferences$Editor";
pub(super) const IMPL: &str = "android/app/SharedPreferencesImpl$EditorImpl";
pub(super) const METHODS: &[(&str, &str)] = &[
    (
        "putString",
        "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/SharedPreferences$Editor;",
    ),
    (
        "putFloat",
        "(Ljava/lang/String;F)Landroid/content/SharedPreferences$Editor;",
    ),
    (
        "putLong",
        "(Ljava/lang/String;J)Landroid/content/SharedPreferences$Editor;",
    ),
    (
        "putInt",
        "(Ljava/lang/String;I)Landroid/content/SharedPreferences$Editor;",
    ),
    (
        "putBoolean",
        "(Ljava/lang/String;Z)Landroid/content/SharedPreferences$Editor;",
    ),
    (
        "remove",
        "(Ljava/lang/String;)Landroid/content/SharedPreferences$Editor;",
    ),
    (
        "putStringSet",
        "(Ljava/lang/String;Ljava/util/Set;)Landroid/content/SharedPreferences$Editor;",
    ),
    ("clear", "()Landroid/content/SharedPreferences$Editor;"),
    ("commit", "()Z"),
    ("apply", "()V"),
];

#[derive(Debug, Clone)]
pub(super) struct Editor {
    owner: u64,
    clear: bool,
    modified: HashMap<Option<Vec<u16>>, Option<Preference<u64>>>,
}

pub(super) fn create(e: &mut Engine, owner: u64) -> Result<Returned, Error> {
    let path = &super::loaded(e, owner)?.path;
    let backup = format!("{path}.bak");
    if e.absent_paths
        .iter()
        .any(|absent| absent == path.as_bytes() || absent == backup.as_bytes())
    {
        return Err(unsupported(
            "preference storage conflicts with declared absence",
        ));
    }
    let (directory, _) = path
        .rsplit_once('/')
        .ok_or_else(|| unsupported("missing preferences directory"))?;
    if !e
        .writable_root(path.as_bytes())
        .is_some_and(|root| root.is_directory(directory.as_bytes()))
    {
        return Err(unsupported(
            "editing requires a declared writable preferences directory",
        ));
    }
    let id = construct(e, &[IMPL], |_, _, _| Ok(()))?;
    e.java_methods.preferences.editors.insert(
        id,
        Editor {
            owner,
            clear: false,
            modified: HashMap::new(),
        },
    );
    Ok(Returned::Reference(id))
}

pub(super) fn stage(
    e: &mut Engine,
    id: u64,
    method: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == IMPL && v.construction == Construction::Complete)
    {
        return Err(unsupported("invalid editor receiver"));
    }
    let change = match (method, args) {
        ("commit", []) => return publish::commit(e, id),
        ("apply", []) => return publish::apply(e, id),
        ("clear", []) => None,
        ("remove", [key]) => Some((key, None)),
        ("putFloat", [key, Register::Word(bits)]) => {
            Some((key, Some(Preference::FloatBits(*bits))))
        }
        ("putLong", [key, Register::Word(lo), Register::Word(hi)]) => {
            Some((key, Some(Preference::Long(super::wide(*lo, *hi) as i64))))
        }
        ("putInt", [key, Register::Word(value)]) => {
            Some((key, Some(Preference::Int(*value as i32))))
        }
        ("putBoolean", [key, Register::Word(value @ 0..=1)]) => {
            Some((key, Some(Preference::Boolean(*value != 0))))
        }
        // SharedPreferencesImpl.java:430–436. Snapshot at put time, not publication.
        ("putStringSet", [key, value]) => {
            let value = reference(value)?;
            let entry = if value == 0 {
                None
            } else {
                let members = super::sets::elements(e, value)?;
                Some(Preference::StringSet(super::sets::copy_strings(
                    e, members,
                )?))
            };
            Some((key, entry))
        }
        ("putString", [key, value]) => {
            let value = reference(value)?;
            let entry = if value == 0 {
                None
            } else {
                strings::contents(e, value)?;
                Some(Preference::String(value))
            };
            Some((key, entry))
        }
        _ => return Err(unsupported("invalid or unsupported editor operation")),
    };
    let change = match change {
        Some((key, entry)) => Some((super::key(e, key)?, entry)),
        None => None,
    };
    let store = &mut e.java_methods.preferences;
    let editor = store
        .editors
        .get_mut(&id)
        .ok_or_else(|| unsupported("missing editor"))?;
    if !store.entries.contains_key(&editor.owner) {
        return Err(unsupported("missing editor's backing preferences"));
    }
    if let Some((key, entry)) = change {
        editor.modified.insert(key, entry);
    } else {
        editor.clear = true;
    }
    Ok(Returned::Reference(id))
}

#[cfg(test)]
mod tests {
    use super::super::{
        invoke,
        tests::{fixture, prefs, DIR},
    };
    use super::*;

    fn editor(e: &mut Engine, store: u64) -> u64 {
        let Returned::Reference(id) = invoke(e, store, "edit", &[]).unwrap() else {
            panic!("missing editor")
        };
        id
    }
    #[test]
    fn editors_keep_private_changes_until_publication() {
        use Register::{Reference, Word};
        let (mut e, ctx, pkg) = fixture();
        e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
        e.mount_writable(DIR.as_bytes()).unwrap();
        let path = format!("{DIR}/user.xml");
        let xml = br#"<map><boolean name="flag" value="false"/></map>"#;
        e.seed_writable_file(&path, xml).unwrap();
        let store = prefs(&mut e, ctx, pkg, "user").unwrap();
        let first = editor(&mut e, store);
        let second = editor(&mut e, store);
        assert_ne!(first, second);
        let flag = Reference(e.new_string("flag").unwrap());
        let same = Reference(e.new_string("flag").unwrap());
        let value = e.new_string("next").unwrap();
        for (method, args) in [
            ("putString", vec![flag, Reference(value)]),
            ("putBoolean", vec![same, Word(1)]),
            ("putString", vec![Word(0), Reference(value)]),
            ("clear", vec![]),
        ] {
            assert_eq!(
                invoke(&mut e, first, method, &args).unwrap(),
                Returned::Reference(first)
            );
        }
        let key = super::super::key(&e, &flag).unwrap();
        let changes = &e.java_methods.preferences.editors[&first];
        assert!(changes.clear);
        assert_eq!(changes.modified.len(), 2);
        assert!(matches!(
            changes.modified[&key],
            Some(Preference::Boolean(true))
        ));
        assert!(matches!(changes.modified[&None],Some(Preference::String(v)) if v==value));
        assert!(e.java_methods.preferences.editors[&second]
            .modified
            .is_empty());
        assert_eq!(
            invoke(&mut e, store, "getBoolean", &[flag, Word(1)]).unwrap(),
            Returned::Word(0)
        );
        invoke(&mut e, first, "putString", &[flag, Word(0)]).unwrap();
        invoke(&mut e, first, "remove", &[Word(0)]).unwrap();
        let changes = &e.java_methods.preferences.editors[&first];
        assert!(changes.modified[&key].is_none() && changes.modified[&None].is_none());
        assert_eq!(e.writable_file_bytes(&path).unwrap(), xml);
    }

    #[test]
    fn read_only_snapshots_do_not_create_editors() {
        let (mut e, ctx, pkg) = fixture();
        e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
        e.mount_read_only(DIR.as_bytes(), []).unwrap();
        let store = prefs(&mut e, ctx, pkg, "user").unwrap();
        assert!(
            matches!(invoke(&mut e,store,"edit",&[]),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("writable"))
        );
        assert!(e.java_methods.preferences.editors.is_empty());
    }
}
