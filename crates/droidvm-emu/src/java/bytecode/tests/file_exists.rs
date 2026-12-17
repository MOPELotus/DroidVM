//! Managed `File.exists()` must preserve the guest filesystem's coverage boundary.
use super::*;
use crate::java::instances;
use crate::Engine;

#[test]
fn file_exists_distinguishes_mounted_entries_from_missing_and_unmodeled_paths() {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
        .unwrap();
    e.mount_read_only(b"/guest", [(b"present".to_vec(), Arc::from([]))])
        .unwrap();
    for (method, dir, file) in [("exists", 1, 1), ("isDirectory", 1, 0), ("isFile", 0, 1)] {
        let source = bootstrap_method_source("Ljava/io/File;", method, "Z", "Z");
        for (path, expected) in [
            ("/guest", Some(dir)),
            ("/guest/present", Some(file)),
            ("/guest/missing", Some(0)),
            ("/outside/present", None),
        ] {
            let id = instances::allocate(&mut e, "java/io/File", "Ljava/io/File;").unwrap();
            let input = e.new_string(path).unwrap();
            crate::java::file::initialize(&mut e, id, input).unwrap();
            for opcode in [0x106e, 0x0174] {
                // invoke-virtual {v0}, File.<query>:()Z; move-result v0; return v0
                let mut caller =
                    ordinary("(Ljava/io/File;)Z", 1, 1, &[opcode, 0, 0, 0x000a, 0x000f]);
                caller.code.as_mut().unwrap().outgoing = 1;
                let result = execute_static(
                    "Example",
                    &caller,
                    Some(&source),
                    &[Register::Reference(id)],
                    Some(&mut e),
                );
                match expected {
                    Some(word) => assert_eq!(result.unwrap(), Returned::Word(word), "{path}"),
                    None => assert!(
                        matches!(result, Err(Error::UnsupportedImport(_))),
                        "{result:?}"
                    ),
                }
                assert_eq!(crate::jni::pending(&e), None);
                assert_eq!(e.java_methods.execution_depth, 0);
                assert_eq!(e.java_methods.frames, Vec::new());
            }
        }
    }
}
