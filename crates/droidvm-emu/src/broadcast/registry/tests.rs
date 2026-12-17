use super::*;
const FIRST: &str = "android.intent.action.CONFIGURATION_CHANGED";
const SECOND: &str = "android.intent.action.LOCALE_CHANGED";
const THIRD: &str = "android.intent.action.MANAGED_PROFILE_ADDED";

fn text(s: &str) -> Arc<[u16]> {
    s.encode_utf16().collect()
}
fn process() -> Process {
    Process {
        uid: 210_042,
        pid: 123,
        thread: 17,
        package: text("example.app"),
    }
}
fn empty() -> StickyActions {
    StickyActions {
        all_users: HashSet::new(),
        current_user: HashSet::new(),
    }
}
fn request(dispatcher: u64, actions: &[&str]) -> Request {
    Request {
        dispatcher,
        user_id: 2,
        filter: Filter {
            actions: actions.iter().map(|s| text(s)).collect(),
            receiver_id: text("example.app.Observer@123"),
            feature: None,
            permission: Some(text("example.READ")),
            flags: 0,
        },
    }
}

#[test]
fn copies_distinct_filters_and_indexes_without_replacing_existing_permissions() {
    let mut registry = Registry::new(process(), true, empty()).unwrap();
    let caller = process();
    let mut req = request(9, &[FIRST, SECOND]);
    assert_eq!(
        registry.register(&caller, req.clone()),
        Ok(Registration::Added)
    );
    req.filter.actions.reverse();
    req.filter.permission = None;
    req.filter.flags = super::super::RECEIVER_NOT_EXPORTED;
    assert_eq!(registry.register(&caller, req), Ok(Registration::Duplicate));
    assert_eq!(
        registry.register(&caller, request(9, &[SECOND])),
        Ok(Registration::Added)
    );
    assert_eq!(
        registry.register(&caller, request(10, &[SECOND])),
        Ok(Registration::Added)
    );
    assert_eq!(registry.receiver_count(), 2);
    assert_eq!(
        registry
            .filters(&text(SECOND))
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [9, 9, 10]
    );
    let (id, filter) = registry.filters(&text(FIRST)).next().unwrap();
    assert_eq!(id, 9);
    assert_eq!(filter.flags, super::super::RECEIVER_EXPORTED);
    assert_eq!(filter.permission, Some(text("example.READ")));
    assert_eq!(filter.actions, [text(FIRST), text(SECOND)]);
}

#[test]
fn checks_every_identity_component_and_the_request_user_before_publication() {
    for invalid in [
        Process {
            uid: 200_042,
            ..process()
        },
        Process {
            pid: 0,
            ..process()
        },
        Process {
            thread: 0,
            ..process()
        },
    ] {
        assert!(matches!(
            Registry::new(invalid, true, empty()),
            Err(Failure::InvalidProcess)
        ));
    }
    let mut r = Registry::new(process(), true, empty()).unwrap();
    for wrong in [
        Process {
            uid: 210_043,
            ..process()
        },
        Process {
            pid: 122,
            ..process()
        },
        Process {
            thread: 18,
            ..process()
        },
        Process {
            package: text("other.app"),
            ..process()
        },
    ] {
        assert_eq!(
            r.register(&wrong, request(1, &[FIRST])),
            Err(Failure::CallerMismatch)
        );
    }
    let mut req = request(1, &[FIRST]);
    req.user_id = 1;
    assert_eq!(r.register(&process(), req), Err(Failure::CrossUser));
    assert_eq!(r.receiver_count(), 0);
    assert_eq!(r.filters(&text(FIRST)).count(), 0);
}

#[test]
fn sticky_candidates_and_unknown_inputs_cannot_partially_publish_a_filter() {
    let mut sticky = empty();
    sticky.all_users.insert(text(SECOND));
    sticky.current_user.insert(text(THIRD));
    let mut r = Registry::new(process(), true, sticky).unwrap();
    for action in [SECOND, THIRD] {
        assert_eq!(
            r.register(&process(), request(1, &[FIRST, action])),
            Err(Failure::StickyMatchRequired)
        );
    }
    assert_eq!(
        r.register(&process(), request(1, &[FIRST, "custom"])),
        Err(Failure::Flags(FlagError::MissingProtection(1)))
    );
    let mut req = request(2, &[FIRST]);
    req.filter.flags = 6;
    assert_eq!(
        r.register(&process(), req),
        Err(Failure::Flags(FlagError::ConflictingExport))
    );
    assert_eq!(
        r.register(&process(), request(0, &[FIRST])),
        Err(Failure::UnsupportedFilter)
    );
    assert_eq!(
        r.register(&process(), request(1, &[FIRST, FIRST])),
        Err(Failure::UnsupportedFilter)
    );
    assert_eq!(r.receiver_count(), 0);
    assert_eq!(r.filters(&text(FIRST)).count(), 0);
}

#[test]
fn limit_counts_dispatchers_not_filters() {
    let mut r = Registry::new(process(), false, empty()).unwrap();
    for id in 1..=1000 {
        assert_eq!(
            r.register(&process(), request(id, &[FIRST])),
            Ok(Registration::Added)
        );
    }
    assert_eq!(
        r.register(&process(), request(1001, &[SECOND])),
        Err(Failure::Limit)
    );
    assert_eq!(
        r.register(&process(), request(1, &[SECOND])),
        Ok(Registration::Added)
    );
    assert_eq!(r.filters(&text(SECOND)).count(), 1);
    assert_eq!(r.receiver_count(), 1000);
}
