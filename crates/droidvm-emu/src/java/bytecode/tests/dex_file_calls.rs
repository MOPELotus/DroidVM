use super::*;
use crate::java::dex_file::sample_engine;
#[test]
fn oat_query_requires_package_access_and_a_live_public_cookie() {
    let mut e = sample_engine();
    let dex = e.open_apk_dex_without_oat("/guest/base.apk").unwrap();
    let source = bootstrap_method_source("Ldalvik/system/DexFile;", "isBackedByOatFile", "Z", "Z");
    for opcode in [0x106e, 0x0174] {
        let mut caller = ordinary(
            "(Ldalvik/system/DexFile;)Z",
            1,
            1,
            &[opcode, 0, 0, 0x000a, 0x000f],
        );
        caller.code.as_mut().unwrap().outgoing = 1;
        let call = |e: &mut crate::Engine, name: &str, id: u64| {
            execute_static(
                name,
                &caller,
                Some(&source),
                &[Register::Reference(id)],
                Some(e),
            )
        };
        assert!(matches!(
            call(&mut e, "dalvik/system/Example", dex),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert!(matches!(
            call(&mut e, "dalvik/system/DexPathList", 0),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert_eq!(
            call(&mut e, "dalvik/system/DexPathList", dex).unwrap(),
            Returned::Word(0)
        );
    }
    e.close_apk_dex(dex).unwrap();
    assert!(matches!(
        crate::java::dex_file::backed_by_oat(&e, dex),
        Err(Error::GuestAbort(_))
    ));
}
