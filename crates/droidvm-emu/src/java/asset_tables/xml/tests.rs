use super::*;
use droidvm_apk::resources::XmlElement;

fn document(depths: &[usize]) -> XmlDocument {
    XmlDocument {
        strings: vec!["element".into()],
        name_indices: vec![0; depths.len()],
        elements: depths
            .iter()
            .map(|&depth| XmlElement {
                name: "element".into(),
                depth,
                attributes: vec![],
            })
            .collect(),
    }
}

#[test]
fn end_tags_keep_their_name_and_depth_until_the_next_event() {
    let xml = document(&[0, 1, 2, 1]);
    let mut a = Cursor::default();
    let mut b = Cursor::default();
    for (event, depth, index) in [
        (2, 1, Some(0)),
        (2, 2, Some(1)),
        (2, 3, Some(2)),
        (3, 3, Some(2)),
        (3, 2, Some(1)),
        (2, 2, Some(3)),
        (3, 2, Some(3)),
        (3, 1, Some(0)),
        (1, 0, None),
    ] {
        assert_eq!(a.advance(&xml).unwrap(), (event, depth));
        assert_eq!(a.current, index);
    }
    assert_eq!(b.advance(&xml).unwrap(), (2, 1));
    assert_eq!(a.advance(&xml).unwrap(), (1, 0));
    assert!(b.advance(&document(&[0, 2])).is_err());
}
