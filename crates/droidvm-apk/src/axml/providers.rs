//! Android 16 ParsedProviderUtils.java:68–160,173–211,
//! ParsedMainComponentUtils.java:64–99 and ParsingPackageUtils.java:3184–3209.
mod startup;
use super::{invalid, string, u16_at, u32_at, walk, ApkError, Attributes};
use crate::{ProviderEntry, ProviderValue};
pub(crate) use startup::select as startup;
use std::collections::{BTreeMap, BTreeSet};

const ANDROID: &str = "http://schemas.android.com/apk/res/android";
// frameworks/base/core/res/res/values/public-final.xml
const IDS: &[(&str, u32)] = &[
    ("name", 0x0101_0003),
    ("enabled", 0x0101_000e),
    ("exported", 0x0101_0010),
    ("process", 0x0101_0011),
    ("multiprocess", 0x0101_0013),
    ("authorities", 0x0101_0018),
    ("initOrder", 0x0101_001a),
    ("value", 0x0101_0024),
    ("resource", 0x0101_0025),
    ("singleUser", 0x0101_03bf),
    ("directBootAware", 0x0101_0505),
    ("splitName", 0x0101_0549),
    ("cantSaveState", 0x0101_056e),
    ("featureFlag", 0x0101_068c),
    ("systemUserOnly", 0x0101_068d),
];

struct Fields<'a> {
    pool: &'a [String],
    values: BTreeMap<&'static str, (u8, u32, u32)>,
}

impl<'a> Fields<'a> {
    fn read(attrs: &Attributes<'a>) -> Result<Self, ApkError> {
        if attrs.namespace != u32::MAX {
            return Err(invalid("namespaced provider manifest element"));
        }
        let mut values = BTreeMap::new();
        attrs.each(|name, id, a| {
            let Some(&(key, resource)) = IDS.iter().find(|&&(k, r)| name == k || id == Some(r))
            else {
                return Ok(());
            };
            let raw = u32_at(a, 8)?;
            if key != name
                || id != Some(resource)
                || string(attrs.pool, u32_at(a, 0)?)? != ANDROID
                || u16_at(a, 12)? != 8
                || a[14] != 0
                || values.insert(key, (a[15], u32_at(a, 16)?, raw)).is_some()
            {
                return Err(invalid(&format!("invalid or duplicate android:{key}")));
            }
            if raw != u32::MAX {
                string(attrs.pool, raw)?;
            }
            if key == "featureFlag" {
                return Err(invalid("unsupported provider featureFlag"));
            }
            Ok(())
        })?;
        Ok(Self {
            pool: attrs.pool,
            values,
        })
    }
    fn boolean(&self, key: &str, default: bool) -> Result<bool, ApkError> {
        match self.values.get(key) {
            None => Ok(default),
            Some(&(0x12, value, _)) => Ok(value != 0),
            _ => Err(invalid(&format!("expected literal boolean android:{key}"))),
        }
    }
    fn text(&self, key: &str, budget: &mut usize) -> Result<String, ApkError> {
        let Some(&(3, index, raw)) = self.values.get(key) else {
            return Err(invalid(&format!("expected literal string android:{key}")));
        };
        let value = string(self.pool, index)?;
        if (key != "value" && value.is_empty())
            || value.contains('\0')
            || (raw != u32::MAX && string(self.pool, raw)? != value)
        {
            return Err(invalid(&format!("invalid provider android:{key}")));
        }
        *budget = budget
            .checked_sub(value.len())
            .ok_or_else(|| invalid("provider strings exceed limit"))?;
        Ok(value.to_owned())
    }
    // Android 16 ParsingPackageUtils.java:3197–3217. A resource takes
    // precedence over android:value. Resolving android:value references
    // would require the guest resource configuration, so reject them here.
    fn metadata_value(&self, budget: &mut usize) -> Result<ProviderValue, ApkError> {
        if let Some(&(ty, id, _)) = self.values.get("resource") {
            if ty != 1 || id >> 24 == 0 || id & 0x00ff_0000 == 0 {
                return Err(invalid("invalid provider metadata resource ID"));
            }
            return Ok(ProviderValue::Resource(id));
        }
        match self.values.get("value") {
            Some(&(3, _, _)) => self.text("value", budget).map(ProviderValue::Text),
            Some(&(4, bits, _)) => Ok(ProviderValue::FloatBits(bits)),
            Some(&(0x12, value, _)) => Ok(ProviderValue::Boolean(value != 0)),
            Some(&(0x10..=0x1f, value, _)) => Ok(ProviderValue::Integer(value as i32)),
            _ => Err(invalid("missing or unsupported provider metadata value")),
        }
    }

    fn provider(&self, budget: &mut usize) -> Result<ProviderEntry, ApkError> {
        self.boolean("exported", false)?;
        self.boolean("directBootAware", false)?;
        for key in ["singleUser", "systemUserOnly"] {
            if self.boolean(key, false)? {
                return Err(invalid(&format!("unsupported provider android:{key}")));
            }
        }
        if self.values.contains_key("splitName") {
            return Err(invalid("unsupported provider splitName"));
        }
        let init_order = match self.values.get("initOrder") {
            None => 0,
            Some(&(0x10 | 0x11, v, _)) => v as i32,
            _ => return Err(invalid("expected integer provider initOrder")),
        };
        let process = self
            .values
            .contains_key("process")
            .then(|| self.text("process", budget))
            .transpose()?;
        if let Some(p) = &process {
            // ComponentParseUtils.java:119–145.
            let part = p.strip_prefix(':').unwrap_or(p);
            if (!p.starts_with(':') && !p.contains('.') && p != "system")
                || part.split('.').any(|s| {
                    !s.starts_with(|c: char| c.is_ascii_alphabetic())
                        || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
            {
                return Err(invalid("invalid provider process name"));
            }
        }
        let name = self.text("name", budget)?;
        if name
            .strip_prefix('.')
            .unwrap_or(&name)
            .split('.')
            .any(str::is_empty)
            || name.contains(['/', ';', '['])
            || name.contains(char::is_whitespace)
        {
            return Err(invalid("invalid provider class name"));
        }
        Ok(ProviderEntry {
            name,
            authorities: self.text("authorities", budget)?,
            enabled: self.boolean("enabled", true)?,
            multiprocess: self.boolean("multiprocess", false)?,
            process,
            init_order,
            meta_data: BTreeMap::new(),
        })
    }
}

pub(crate) fn parse(data: &[u8]) -> Result<Vec<ProviderEntry>, ApkError> {
    declarations(data, None)
}

fn declarations(data: &[u8], package: Option<&str>) -> Result<Vec<ProviderEntry>, ApkError> {
    let mut providers = Vec::new();
    let mut authorities = BTreeSet::new();
    let mut seen = false;
    let mut app = false;
    let mut provider = false;
    let mut metadata = false;
    let mut budget = 16 * 1024 * 1024;
    walk(data, true, |depth, element, attrs| {
        if depth == 1 {
            app = element == "application";
        }
        if depth <= 2 {
            provider = depth == 2 && app && element == "provider";
        }
        if depth <= 3 {
            metadata = depth == 3 && provider && element == "meta-data";
        }
        match depth {
            0 => {
                if let Some(package) = package {
                    startup::check_identity(&attrs, package)?;
                } else {
                    attrs.each(|_, _, _| Ok(()))?;
                }
            }
            1 if app => {
                let fields = Fields::read(&attrs)?;
                if let Some(package) = package {
                    if fields.values.contains_key("process")
                        && fields.text("process", &mut budget)? != package
                    {
                        return Err(invalid("non-default application process"));
                    }
                }
                if seen
                    || !fields.boolean("enabled", true)?
                    || fields.boolean("cantSaveState", false)?
                {
                    return Err(invalid("duplicate, disabled or heavy-weight application"));
                }
                seen = true;
            }
            2 if app && element == "sdk-library" && package.is_some() => {
                return Err(invalid("unsupported SDK library startup"))
            }
            2 if provider => {
                let entry = Fields::read(&attrs)?.provider(&mut budget)?;
                for authority in entry.authorities.split(';') {
                    if authority.is_empty()
                        || authority.contains(char::is_whitespace)
                        || !authorities.insert(authority.to_owned())
                    {
                        return Err(invalid("invalid or duplicate provider authority"));
                    }
                }
                providers.push(entry);
            }
            3 if metadata => {
                let fields = Fields::read(&attrs)?;
                let name = fields.text("name", &mut budget)?;
                let value = fields.metadata_value(&mut budget)?;
                let entry = providers
                    .last_mut()
                    .ok_or_else(|| invalid("missing provider"))?;
                if entry.meta_data.insert(name, value).is_some() {
                    return Err(invalid("duplicate provider meta-data key"));
                }
            }
            3 if provider && element == "intent-filter" => {
                return Err(invalid("unsupported provider intent-filter ordering"))
            }
            _ if metadata => return Err(invalid("unexpected provider meta-data child")),
            _ => attrs.each(|_, _, _| Ok(()))?,
        }
        Ok(())
    })?;
    if !seen {
        return Err(invalid("missing application"));
    }
    Ok(providers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axml::pool_tests::pool;

    const NONE: u32 = u32::MAX;
    const STR: u32 = 0x0300_0008;
    const BOOL: u32 = 0x1200_0008;
    const INT: u32 = 0x1000_0008;
    type Attr = [u32; 5];
    const NAME: Attr = [15, 0, NONE, STR, 20];
    const AUTH: Attr = [15, 5, NONE, STR, 21];
    const KEY: Attr = [15, 0, NONE, STR, 22];
    const VALUE: Attr = [15, 7, NONE, STR, 23];

    fn start(xml: &mut Vec<u32>, tag: u32, attrs: &[Attr]) {
        let n = attrs.len() as u32;
        xml.extend([
            0x0010_0102,
            36 + 20 * n,
            1,
            NONE,
            NONE,
            tag,
            0x0014_0014,
            n,
            0,
        ]);
        xml.extend(attrs.iter().flatten());
    }
    fn end(xml: &mut Vec<u32>, tag: u32) {
        xml.extend([0x0010_0103, 24, 1, NONE, NONE, tag]);
    }
    fn manifest(body: impl FnOnce(&mut Vec<u32>)) -> Vec<u8> {
        with_headers(&[[NONE, 29, NONE, STR, 30]], &[], body)
    }
    fn with_headers(root: &[Attr], app: &[Attr], body: impl FnOnce(&mut Vec<u32>)) -> Vec<u8> {
        let mut offsets = Vec::new();
        let mut data = Vec::new();
        let words = [
            ANDROID,
            "manifest",
            "application",
            "provider",
            "meta-data",
            ".P",
            "a;b",
            "example.Key",
            "example.Value",
            ":worker",
            "c",
            "Other",
            "activity",
            "intent-filter",
            "package",
            "example.app",
            "sharedUserId",
            "Aa",
            ".BB",
            "example.app.P",
            "d",
            "e",
            "f",
            "g",
            "h",
            "i",
            "j",
            "A",
            "Z",
        ];
        for s in IDS.iter().map(|&(s, _)| s).chain(words) {
            offsets.push(data.len() as u32);
            data.extend([s.len() as u8; 2]);
            data.extend(s.as_bytes());
            data.push(0);
        }
        data.resize(data.len().next_multiple_of(4), 0);
        let mut out = vec![3, 0, 8, 0, 0, 0, 0, 0];
        out.extend(pool(0x100, &offsets, &data, false));
        let mut xml = vec![0x0008_0180, 8 + 4 * IDS.len() as u32];
        xml.extend(IDS.iter().map(|&(_, id)| id));
        start(&mut xml, 16, root);
        start(&mut xml, 17, app);
        body(&mut xml);
        end(&mut xml, 17);
        end(&mut xml, 16);
        out.extend(xml.into_iter().flat_map(u32::to_le_bytes));
        let n = out.len() as u32;
        out[4..8].copy_from_slice(&n.to_le_bytes());
        out
    }
    fn archive(manifest: &[u8]) -> zip::ZipArchive<std::io::Cursor<Vec<u8>>> {
        use std::io::{Cursor, Write};
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "AndroidManifest.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.write_all(manifest).unwrap();
        crate::open_unique(writer.finish().unwrap()).unwrap()
    }

    #[test]
    fn startup_uses_component_map_order_for_ties_and_signed_priorities() {
        let xml = manifest(|xml| {
            // JDK package + class hash codes for example.app.Aa and .BB
            // both equal 1540731854. Other is -1492979460, P is -1831603748.
            for (name, authority, priority) in [
                (32, 21, 0),
                (33, 25, 0),
                (26, 35, 0),
                (20, 36, 0),
                (22, 37, i32::MIN),
                (23, 38, i32::MAX),
            ] {
                start(
                    xml,
                    18,
                    &[
                        [15, 0, NONE, STR, name],
                        [15, 5, NONE, STR, authority],
                        [15, 6, NONE, INT, priority as u32],
                    ],
                );
                end(xml, 18);
            }
        });
        let mut zip = archive(&xml);
        let entries = crate::default_process_providers(&mut zip, "example.app").unwrap();
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            [
                "example.Value",
                "example.app.BB",
                "example.app.Aa",
                "example.app.Other",
                "example.app.P",
                "example.Key"
            ]
        );
        assert!(crate::default_process_providers(&mut zip, "example.other").is_err());
    }

    #[test]
    fn multiprocess_does_not_bypass_startup_process_or_enabled_filter() {
        let xml = manifest(|xml| {
            for (name, authority, attr) in [
                (20, 21, [15, 1, NONE, BOOL, 0]),
                (34, 25, [15, 3, NONE, STR, 30]), // duplicate disabled .P
                (26, 35, [15, 3, NONE, STR, 24]), // :worker
                (42, 36, [15, 3, NONE, STR, 22]), // example.Key
                (43, 37, [15, 3, NONE, STR, 30]), // explicit main
            ] {
                start(
                    xml,
                    18,
                    &[
                        [15, 0, NONE, STR, name],
                        [15, 5, NONE, STR, authority],
                        [15, 4, NONE, BOOL, NONE],
                        attr,
                    ],
                );
                end(xml, 18);
            }
        });
        let mut zip = archive(&xml);
        let raw = crate::application_providers(&mut zip).unwrap();
        assert_eq!(raw.len(), 5);
        assert!(raw.iter().all(|p| p.multiprocess));
        assert_eq!(raw[0].name, ".P");
        let selected = crate::default_process_providers(&mut zip, "example.app").unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].name, "example.app.Z");
        assert!(selected[0].multiprocess);
    }

    #[test]
    fn startup_requires_unambiguous_package_and_default_process() {
        let pkg = [NONE, 29, NONE, STR, 30];
        for (root, app) in [
            (vec![], vec![]),
            (vec![pkg, pkg], vec![]),
            (vec![pkg, [15, 31, NONE, STR, 30]], vec![]),
            (vec![pkg], vec![[15, 3, NONE, STR, 24]]),
            (vec![pkg], vec![[15, 1, NONE, BOOL, 0]]),
        ] {
            let xml = with_headers(&root, &app, |_| {});
            assert!(crate::default_process_providers(&mut archive(&xml), "example.app").is_err());
        }
    }

    #[test]
    fn providers_preserve_manifest_order_and_own_metadata_only() {
        let bytes = manifest(|xml| {
            start(
                xml,
                18,
                &[
                    NAME,
                    AUTH,
                    [15, 1, NONE, BOOL, 0],
                    [15, 4, NONE, BOOL, NONE],
                    [15, 6, NONE, INT, (-4i32) as u32],
                    [15, 3, NONE, STR, 24],
                ],
            );
            start(xml, 19, &[KEY, VALUE]);
            end(xml, 19);
            end(xml, 18);
            start(xml, 27, &[]);
            start(xml, 19, &[KEY]);
            end(xml, 19);
            end(xml, 27);
            start(xml, 18, &[[15, 0, NONE, STR, 26], [15, 5, NONE, STR, 25]]);
            end(xml, 18);
        });
        let entries = parse(&bytes).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0],
            ProviderEntry {
                name: ".P".into(),
                authorities: "a;b".into(),
                enabled: false,
                multiprocess: true,
                process: Some(":worker".into()),
                init_order: -4,
                meta_data: BTreeMap::from([(
                    "example.Key".into(),
                    ProviderValue::Text("example.Value".into())
                )])
            }
        );
        assert!(entries[1].enabled);
        assert_eq!(entries[1].init_order, 0);
        assert_eq!(entries[1].process, None);
        assert!(entries[1].meta_data.is_empty());
        assert_eq!(parse(&manifest(|_| {})).unwrap(), Vec::new());
    }

    #[test]
    fn rejects_invalid_attributes_and_unsupported_activation_rules() {
        for attrs in [
            vec![NAME],
            vec![AUTH],
            vec![NAME, AUTH, NAME],
            vec![NAME, [NONE, 5, NONE, STR, 21]],
            vec![NAME, [15, 5, 21, STR, 20]],
            vec![NAME, AUTH, [15, 6, NONE, BOOL, 1]],
            vec![NAME, AUTH, [15, 1, NONE, INT, 1]],
            vec![NAME, AUTH, [15, 4, NONE, INT, NONE]],
            vec![NAME, AUTH, [15, 9, NONE, BOOL, NONE]],
            vec![NAME, AUTH, [15, 11, NONE, STR, 25]],
            vec![NAME, AUTH, [15, 13, NONE, STR, 25]],
            vec![NAME, AUTH, [15, 3, NONE, STR, 25]],
        ] {
            assert!(
                parse(&manifest(|xml| {
                    start(xml, 18, &attrs);
                    end(xml, 18);
                }))
                .is_err(),
                "{attrs:?}"
            );
        }
        let bytes = manifest(|xml| {
            let ns = xml.len() + 4;
            start(xml, 18, &[NAME, AUTH]);
            xml[ns] = 15;
            end(xml, 18);
            let i = xml.len() - 2;
            xml[i] = 15;
        });
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn metadata_preserves_types_and_resource_precedence() {
        let values = [
            ([15, 7, NONE, INT, u32::MAX], ProviderValue::Integer(-1)),
            ([15, 7, NONE, BOOL, 1], ProviderValue::Boolean(true)),
            (
                [15, 7, NONE, 0x1c00_0008, 0xff00_0000],
                ProviderValue::Integer(-16_777_216),
            ),
            (
                [15, 7, NONE, 0x0400_0008, 0x8000_0000],
                ProviderValue::FloatBits(0x8000_0000),
            ),
            (
                [15, 8, NONE, 0x0100_0008, 0x7f01_0001],
                ProviderValue::Resource(0x7f01_0001),
            ),
        ];
        for (attr, expected) in values {
            let bytes = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                let mut attrs = vec![KEY, attr];
                if attr[1] == 8 {
                    attrs.push(VALUE);
                }
                start(xml, 19, &attrs);
                end(xml, 19);
                end(xml, 18);
            });
            assert_eq!(parse(&bytes).unwrap()[0].meta_data["example.Key"], expected);
        }
    }

    #[test]
    fn rejects_duplicate_authorities_and_unrepresentable_metadata() {
        for metadata in [
            vec![KEY],
            vec![KEY, VALUE, VALUE],
            vec![KEY, [15, 7, NONE, 0x0100_0008, 0x7f01_0000]],
            vec![KEY, [15, 8, NONE, 0x0100_0008, 1]],
        ] {
            let bytes = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                start(xml, 19, &metadata);
                end(xml, 19);
                end(xml, 18);
            });
            assert!(parse(&bytes).is_err());
        }
        for tag in [18, 19, 28] {
            let bytes = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                if tag == 18 {
                    end(xml, 18);
                    start(xml, 18, &[[15, 0, NONE, STR, 26], AUTH]);
                } else {
                    for _ in 0..2 {
                        start(xml, tag, &[KEY, VALUE]);
                        end(xml, tag);
                    }
                }
                end(xml, 18);
            });
            assert!(parse(&bytes).is_err());
        }
    }
}
