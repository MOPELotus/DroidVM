//! Method tables shared by JNI lookup and DEX invocation.
use crate::java::bytecode::{Register, Returned};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

type Invocation = fn(&mut Engine, Option<u64>, &str, &str, &[Register]) -> Result<Returned, Error>;
macro_rules! providers {
    ($($module:ident),+) => {
        pub(in crate::java) fn definitions(owner:&str) -> impl Iterator<Item=Method> {
            std::iter::empty()$(.chain(super::$module::definitions(owner)))+
        }

        pub(in crate::java) fn resolve(e:&Engine, owner:&str, name:&str, desc:&str, is_static:bool) -> Result<Option<Invocation>,Error> {
            $(if super::$module::declared(e,owner,name,desc,is_static)? {
                return Ok(Some(super::$module::invoke));
            })+
            Ok(None)
        }
    };
}
providers!(calendar, time_zone, number_format);
