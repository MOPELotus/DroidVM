// Android 16 bionic system_properties.cpp: short, immutable property values.
// Only explicitly mapped build fields enter the process property store.
use crate::{libc_memory, Engine, Error};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, io::Write, path::Path};

const PROP_VALUE_MAX: usize = 92;

#[derive(Deserialize)]
struct Profile {
    package: String,
    device_sha256: String,
    apk_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildFields {
    android_version: String,
    sdk_int: u32,
    device_model: String,
    device_name: String,
    device_board: String,
    device_product: String,
    device_brand: String,
    device_manufacturer: String,
    device_fingerprint: String,
    build_id: String,
    build_incremental: String,
    build_type: String,
    build_tags: String,
    cpu: Cpu,
    memory: Option<Memory>,
    config_low_ram: Option<bool>,
    debug_force_low_ram: Option<bool>,
    db_log_detailed: Option<bool>,
    debug_sqlite_no_double_quoted_strs: Option<bool>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Memory {
    total_kb: i64,
    available_kb: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cpu {
    min_freq_khz: Option<u32>,
    max_freq_khz: Option<u32>,
    abi: String,
    abilist: String,
    hardware: String,
    cores: std::num::NonZeroU16,
}

#[derive(Default)]
pub(crate) struct Store {
    pub(crate) running_app_processes: Option<std::sync::Arc<[crate::RunningAppProcess]>>,
    frequencies: Option<(u32, u32)>,
    memory: Option<Memory>,
    proc_version: Option<Vec<u8>>,
    density_bound: bool,
    timeout_multiplier: Option<i32>,
    cores: Option<std::num::NonZeroU16>,
    /// `/sys/devices/soc0/*` values. Every node is device-specific and is
    /// never derived: an unbound node stays unmodeled rather than reporting a
    /// guess.
    soc: HashMap<String, Vec<u8>>,
    /// IPv6 interfaces reported by `/proc/net/if_inet6`. Each entry is an
    /// explicit input: the guest fingerprint reads them, and an unbound
    /// interface set stays unmodeled rather than reporting a guess.
    inet6: Option<Vec<Inet6Interface>>,
    entries: HashMap<&'static str, Vec<u8>>,
}

/// One row of `/proc/net/if_inet6`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inet6Interface {
    /// The 128-bit address in network byte order.
    pub address: [u8; 16],
    /// The kernel interface index.
    pub index: u32,
    /// The prefix length in bits.
    pub prefix_len: u8,
    /// The address scope (`0x20` link, `0x40` site, `0x80` global).
    pub scope: u8,
    /// The kernel interface flags.
    pub flags: u32,
    /// The interface name, which must be a single component.
    pub name: String,
}

fn invalid(reason: &str) -> Error {
    Error::DeviceProfile(reason.to_owned())
}

// Restrict the application's class-loader scope to complete package segments.
fn application_prefix(package: &str) -> Result<String, Error> {
    if !package.contains('.')
        || !package.split('.').all(|part| {
            let mut chars = part.bytes();
            chars.next().is_some_and(|b| b.is_ascii_alphabetic())
                && chars.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    {
        return Err(invalid("invalid application package name"));
    }
    Ok(format!("{}/", package.replace('.', "/")))
}

pub(crate) const POSSIBLE: &[u8] = b"/sys/devices/system/cpu/possible";
/// Every device-specific identifier under this prefix is an explicit input.
pub(crate) const SOC_PREFIX: &[u8] = b"/sys/devices/soc0/";
pub(crate) const IF_INET6: &[u8] = b"/proc/net/if_inet6";

const TIMEOUT: &str = "ro.hw_timeout_multiplier";

impl Engine {
    /// Set the cpufreq limits in kHz for subsequent sysfs opens.
    pub fn configure_cpu_frequencies(&mut self, min_khz: u32, max_khz: u32) -> Result<(), Error> {
        self.properties.bind_frequencies(min_khz, max_khz)
    }

    /// Bind the complete guest /proc/version banner without its final newline.
    /// Android common android16-6.12 fs/proc/version.c:10–15,19–24.
    pub fn configure_proc_version(&mut self, line: &str) -> Result<(), Error> {
        if line.is_empty() || line.contains(['\0', '\r', '\n']) {
            return Err(invalid("expected one kernel version line"));
        }
        if self.properties.proc_version.is_some()
            || self.absent_paths.iter().any(|p| p == b"/proc/version")
        {
            return Err(invalid("conflicting guest /proc/version configuration"));
        }
        self.properties.proc_version = Some(format!("{line}\n").into_bytes());
        Ok(())
    }

    pub(crate) fn proc_version(&self) -> Result<&[u8], Error> {
        self.properties
            .proc_version
            .as_deref()
            .ok_or_else(|| Error::UnsupportedImport("unbound guest /proc/version".into()))
    }

    /// Update guest RAM statistics in KiB for subsequent opens of /proc/meminfo.
    pub fn configure_memory(&mut self, total_kb: i64, available_kb: i64) -> Result<(), Error> {
        self.properties.bind_memory(Memory {
            total_kb,
            available_kb,
        })
    }

    /// Bind the immutable Android hardware timeout property. None explicitly
    /// records absence and selects the framework default from Build.java.
    pub fn configure_hardware_timeout(&mut self, value: Option<i32>) -> Result<(), Error> {
        if self.properties.timeout_multiplier.is_some() {
            return Err(invalid("hardware timeout already configured"));
        }
        if let Some(n) = value {
            self.properties.insert(TIMEOUT, n.to_string())?;
        }
        self.properties.timeout_multiplier = Some(value.unwrap_or(1));
        Ok(())
    }

    pub fn hardware_timeout_multiplier(&self) -> Result<i32, Error> {
        self.properties
            .timeout_multiplier
            .ok_or_else(|| invalid("missing hardware timeout property snapshot"))
    }

    /// Bind one `/sys/devices/soc0/<name>` node to a device-specific value.
    ///
    /// `SoC` identifiers are never derived: an unbound node stays unmodeled
    /// instead of reporting a guess.
    /// Bind the IPv6 interfaces `/proc/net/if_inet6` reports.
    ///
    /// Each row is a device observation, so it is an explicit input. An
    /// unbound table stays unmodeled rather than reporting an empty or
    /// invented one.
    pub fn configure_ipv6_interfaces(
        &mut self,
        interfaces: Vec<Inet6Interface>,
    ) -> Result<(), Error> {
        self.properties.bind_inet6(interfaces)
    }

    pub fn configure_soc_node(&mut self, name: &str, value: &str) -> Result<(), Error> {
        self.properties.bind_soc_node(name, value)
    }
}

const PANEL: &str = "ro.sf.lcd_density";
const OVERRIDE: &str = "qemu.sf.lcd_density";

impl Store {
    fn bind_frequencies(&mut self, min: u32, max: u32) -> Result<(), Error> {
        if min == 0 || min > max {
            return Err(invalid("expected 0 < minFreqKhz <= maxFreqKhz"));
        }
        self.frequencies = Some((min, max));
        Ok(())
    }

    pub(crate) fn cpu_node(&self, path: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        // No hotplug or offline mask: all configured CPUs are present and online.
        if matches!(
            path,
            POSSIBLE | b"/sys/devices/system/cpu/present" | b"/sys/devices/system/cpu/online"
        ) {
            return self.possible().map(Some);
        }
        let Some((id, node)) = path
            .strip_prefix(b"/sys/devices/system/cpu/cpu")
            .and_then(|s| std::str::from_utf8(s).ok())
            .and_then(|s| s.split_once('/'))
        else {
            return Ok(None);
        };
        let Ok(cpu) = id.parse::<u16>() else {
            return Ok(None);
        };
        if id != cpu.to_string() || self.cores.is_none_or(|n| cpu >= n.get()) {
            return Ok(None);
        }
        // Flat topology: one package, one logical CPU per core (no SMT data).
        let value = match node {
            "topology/core_id" => Some(u32::from(cpu)),
            "topology/physical_package_id" => Some(0),
            "cpufreq/cpuinfo_max_freq" | "cpufreq/scaling_max_freq" => {
                self.frequencies.map(|(_, max)| max)
            }
            // With no load trace, snapshot the idle state at the configured minimum.
            "cpufreq/cpuinfo_min_freq"
            | "cpufreq/scaling_min_freq"
            | "cpufreq/scaling_cur_freq" => self.frequencies.map(|(min, _)| min),
            _ => None,
        };
        Ok(value.map(|v| format!("{v}\n").into_bytes()))
    }

    fn bind_memory(&mut self, memory: Memory) -> Result<(), Error> {
        if memory.total_kb <= 0 || !(0..=memory.total_kb).contains(&memory.available_kb) {
            return Err(invalid(
                "expected totalKb > 0 and 0 <= availableKb <= totalKb",
            ));
        }
        self.memory = Some(memory);
        Ok(())
    }

    pub(crate) fn memory_kb(&self) -> Result<(i64, i64), Error> {
        self.memory
            .map(|m| (m.total_kb, m.available_kb))
            .ok_or_else(|| invalid("missing memory for /proc/meminfo"))
    }

    pub(crate) fn bind_density(
        &mut self,
        panel: Option<i32>,
        emulator: Option<i32>,
    ) -> Result<(), Error> {
        if self.density_bound || panel.into_iter().chain(emulator).any(|n| n <= 0) {
            return Err(invalid("invalid or already configured display properties"));
        }
        for (key, value) in [(PANEL, panel), (OVERRIDE, emulator)] {
            if let Some(number) = value {
                self.insert(key, number.to_string())?;
            }
        }
        self.density_bound = true;
        Ok(())
    }

    pub(crate) fn device_density(&self) -> Result<u32, Error> {
        if !self.density_bound {
            return Err(invalid("missing display property snapshot"));
        }
        let mut density = 160;
        for key in [PANEL, OVERRIDE] {
            if let Some(value) = self.entries.get(key) {
                density = value
                    .strip_suffix(&[0])
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| invalid("invalid display density"))?;
            }
        }
        Ok(density)
    }

    // The device profile models contiguous logical IDs, with no online mask.
    // Bionic get_nprocs_conf counts the CPUs listed in this same sysfs node.
    pub(crate) fn configured_processors(&self) -> Result<u32, Error> {
        self.cores
            .map(|n| u32::from(n.get()))
            .ok_or_else(|| invalid("missing configured processor count"))
    }

    pub(crate) fn possible(&self) -> Result<Vec<u8>, Error> {
        Ok(match self.configured_processors()? {
            1 => b"0\n".to_vec(),
            n => format!("0-{}\n", n - 1).into_bytes(),
        })
    }

    /// Bind the two `/sys/devices/soc0` values a device reports.
    ///
    /// Both are device-specific identifiers, so they are explicit inputs. The
    /// caller supplies the text the kernel node would hold, without the
    /// trailing newline `sysfs` reads append.
    /// Bind one `/sys/devices/soc0` node to the text the kernel would hold.
    ///
    /// The node name must be a single component under the prefix; `sysfs`
    /// entries are one line of text, so an embedded newline or NUL is invalid.
    pub(crate) fn bind_soc_node(&mut self, name: &str, value: &str) -> Result<(), Error> {
        if name.is_empty()
            || name.contains('/')
            || name.contains('\0')
            || value.is_empty()
            || value.contains('\0')
            || value.contains('\n')
        {
            return Err(invalid("invalid soc sysfs node"));
        }
        if self.soc.contains_key(name) {
            return Err(invalid("soc sysfs node already bound"));
        }
        self.soc
            .insert(name.to_owned(), format!("{value}\n").into_bytes());
        Ok(())
    }

    /// Bind the IPv6 interfaces a device reports.
    pub(crate) fn bind_inet6(&mut self, interfaces: Vec<Inet6Interface>) -> Result<(), Error> {
        if self.inet6.is_some() {
            return Err(invalid("ipv6 interfaces already bound"));
        }
        for interface in &interfaces {
            if interface.name.is_empty()
                || interface.name.contains('/')
                || interface.name.contains(' ')
                || interface.name.contains('\n')
                || interface.prefix_len > 128
            {
                return Err(invalid("invalid ipv6 interface"));
            }
        }
        self.inet6 = Some(interfaces);
        Ok(())
    }

    pub(crate) fn inet6_interfaces(&self) -> Option<&[Inet6Interface]> {
        self.inet6.as_deref()
    }

    /// The `/proc/net/if_inet6` text, or `None` while no interface is bound.
    ///
    /// The kernel prints one fixed-width row per interface, so an empty table
    /// is a real answer and stays distinguishable from an unbound one.
    pub(crate) fn if_inet6(&self) -> Option<Vec<u8>> {
        let interfaces = self.inet6.as_ref()?;
        let mut out = Vec::new();
        for interface in interfaces {
            for byte in interface.address {
                write!(out, "{byte:02x}").unwrap();
            }
            writeln!(
                out,
                " {:02x} {:02x} {:02x} {:08x} {}",
                interface.index,
                interface.prefix_len,
                interface.scope,
                interface.flags,
                interface.name
            )
            .unwrap();
        }
        Some(out)
    }

    /// The bound `/sys/devices/soc0` node, or `None` while it stays unmodeled.
    pub(crate) fn soc(&self, path: &[u8]) -> Option<&[u8]> {
        let name = path.strip_prefix(SOC_PREFIX)?;
        if name.is_empty() || name.contains(&b'/') {
            return None;
        }
        self.soc
            .get(std::str::from_utf8(name).ok()?)
            .map(Vec::as_slice)
    }

    pub(super) fn verified(
        profile: &Path,
        device: &Path,
        apk_digest: &str,
    ) -> Result<(Self, String), Error> {
        let metadata: Profile = serde_json::from_slice(&std::fs::read(profile)?)
            .map_err(|_| invalid("invalid version profile"))?;
        let bytes = std::fs::read(device)?;
        if metadata.apk_sha256 != apk_digest
            || metadata.device_sha256 != format!("{:x}", Sha256::digest(&bytes))
        {
            return Err(invalid("device or APK hash mismatch"));
        }
        Ok((
            Self::from_device(&bytes)?,
            application_prefix(&metadata.package)?,
        ))
    }
    fn from_device(bytes: &[u8]) -> Result<Self, Error> {
        let d: BuildFields = serde_json::from_slice(bytes)
            .map_err(|_| invalid("missing or malformed Android build fields"))?;
        if d.sdk_int != 36 || d.android_version != "16" || d.cpu.abi != "arm64-v8a" {
            return Err(invalid("unsupported Android release or primary ABI"));
        }
        let abis: Vec<_> = d.cpu.abilist.split(',').map(str::trim).collect();
        if abis.first() != Some(&d.cpu.abi.as_str()) || abis.iter().any(|item| item.is_empty()) {
            return Err(invalid("invalid device ABI list"));
        }
        let mut store = Store {
            cores: Some(d.cpu.cores),
            ..Default::default()
        };
        match (d.cpu.min_freq_khz, d.cpu.max_freq_khz) {
            (Some(min), Some(max)) => store.bind_frequencies(min, max)?,
            (None, None) => (),
            _ => return Err(invalid("expected both CPU frequency limits")),
        }
        for (key, value) in [
            ("ro.config.low_ram", d.config_low_ram),
            ("debug.force_low_ram", d.debug_force_low_ram),
            ("db.log.detailed", d.db_log_detailed),
            (
                "debug.sqlite.no_double_quoted_strs",
                d.debug_sqlite_no_double_quoted_strs,
            ),
        ] {
            if let Some(value) = value {
                store.insert(key, value.to_string())?;
            }
        }
        if let Some(memory) = d.memory {
            store.bind_memory(memory)?;
        }
        for (name, value) in [
            ("ro.build.version.sdk", d.sdk_int.to_string()),
            ("ro.build.version.release", d.android_version),
            ("ro.build.version.incremental", d.build_incremental),
            ("ro.build.id", d.build_id),
            ("ro.build.type", d.build_type),
            ("ro.build.tags", d.build_tags),
            ("ro.build.fingerprint", d.device_fingerprint),
            ("ro.product.model", d.device_model),
            ("ro.product.device", d.device_name),
            ("ro.product.board", d.device_board),
            ("ro.product.name", d.device_product),
            ("ro.product.brand", d.device_brand),
            ("ro.product.manufacturer", d.device_manufacturer),
            ("ro.product.cpu.abi", d.cpu.abi),
            ("ro.product.cpu.abilist", abis.join(",")),
            ("ro.hardware", d.cpu.hardware),
        ] {
            store.insert(name, value)?;
        }
        Ok(store)
    }

    // Return the same short property bytes used by bionic, without the C terminator.
    pub(crate) fn required_text(&self, name: &str) -> Result<&str, Error> {
        self.text(name)
            .ok_or_else(|| invalid(&format!("missing or invalid property {name}")))
    }

    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.entries
            .get(name)
            .and_then(|v| v.strip_suffix(&[0]))
            .and_then(|v| std::str::from_utf8(v).ok())
            .filter(|s| !s.is_empty())
    }

    #[cfg(test)]
    pub(crate) fn device_fixture() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../device/device.json");
        Self::from_device(&std::fs::read(path).unwrap()).unwrap()
    }
    fn insert(&mut self, name: &'static str, value: String) -> Result<(), Error> {
        let mut bytes = value.into_bytes();
        if bytes.contains(&0) || bytes.len() >= PROP_VALUE_MAX {
            return Err(invalid("embedded NUL or unsupported long property"));
        }
        bytes.push(0);
        self.entries.insert(name, bytes);
        Ok(())
    }
}

pub(crate) fn get(e: &mut Engine) -> Result<(), Error> {
    let name = e.reg(0)?;
    let dest = e.reg(1)?;
    let length = libc_memory::length(e, name)?;
    // No PROP_NAME_MAX truncation: only short-circuit after validating the
    // entire NUL-terminated input, even for names longer than any stored key.
    let key = if [PANEL, OVERRIDE, TIMEOUT]
        .iter()
        .any(|key| key.len() as u64 == length)
        || e.properties
            .entries
            .keys()
            .any(|s| s.len() as u64 == length)
    {
        e.read(name, length as usize)?
    } else {
        Vec::new()
    };
    let name = std::str::from_utf8(&key).ok();
    if name == Some(TIMEOUT) {
        e.hardware_timeout_multiplier()?;
    }
    if !e.properties.density_bound && matches!(name, Some(PANEL | OVERRIDE)) {
        return Err(invalid("missing display property snapshot"));
    }
    let value = name
        .and_then(|k| e.properties.entries.get(k))
        .cloned()
        .unwrap_or_else(|| vec![0]);
    e.write(dest, &value)?;
    e.set_ret(value.len() as u64 - 1)
}

#[cfg(test)]
mod validation {
    use super::*;
    #[test]
    fn short_values_are_counted_in_bytes_and_rejected_before_publication() {
        let mut store = Store::default();
        store.insert("key", "a".repeat(91)).unwrap();
        assert!(store.insert("key", "é".repeat(46)).is_err());
        assert!(store.insert("key", "bad\0text".into()).is_err());
        assert_eq!(store.entries["key"].len(), 92);
        assert_eq!(store.entries["key"].last(), Some(&0));
    }

    #[test]
    fn application_names_use_complete_package_segments() {
        assert_eq!(
            application_prefix("org.example_2.client").unwrap(),
            "org/example_2/client/"
        );
        for package in [
            "", "app", "org..app", "org.app.", "org.2app", "org.ap/p", "org.app;",
        ] {
            assert!(application_prefix(package).is_err());
        }
    }

    #[test]
    fn device_hash_and_verified_apk_must_both_match() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let profile = root.join("profiles/generic/profile.json");
        let device = root.join("device/device.json");
        let record: Profile = serde_json::from_slice(&std::fs::read(&profile).unwrap()).unwrap();
        assert!(Store::verified(&profile, &device, &record.apk_sha256).is_ok());
        assert!(Store::verified(&profile, &device, "wrong").is_err());
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("device.json");
        std::fs::write(&other, b"{}").unwrap();
        assert!(Store::verified(&profile, &other, &record.apk_sha256).is_err());
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod soc_tests {
    use super::*;

    #[test]
    fn a_bound_node_reads_back_as_one_line_and_an_unbound_one_stays_unmodeled() {
        let mut store = Store::default();
        assert_eq!(store.soc(b"/sys/devices/soc0/family"), None);
        store.bind_soc_node("family", "GENERIC-SOC").unwrap();
        assert_eq!(
            store.soc(b"/sys/devices/soc0/family"),
            Some(&b"GENERIC-SOC\n"[..])
        );
        // An unbound sibling is never answered from a bound one.
        assert_eq!(store.soc(b"/sys/devices/soc0/revision"), None);
        // Only names directly under the prefix are nodes.
        assert_eq!(store.soc(b"/sys/devices/soc0"), None);
        assert_eq!(store.soc(b"/sys/devices/soc0/family/child"), None);
        assert_eq!(store.soc(b"/sys/devices/soc1/family"), None);
    }

    #[test]
    fn a_node_cannot_be_bound_twice_or_with_an_invalid_name_or_value() {
        let mut store = Store::default();
        store.bind_soc_node("family", "GENERIC-SOC").unwrap();
        assert!(matches!(
            store.bind_soc_node("family", "GENERIC-SOC"),
            Err(Error::DeviceProfile(_))
        ));
        for (name, value) in [
            ("", "GENERIC-SOC"),
            ("a/b", "GENERIC-SOC"),
            ("family\0", "GENERIC-SOC"),
            ("model", ""),
            ("model", "a\nb"),
            ("model", "a\0b"),
        ] {
            assert!(
                matches!(
                    store.bind_soc_node(name, value),
                    Err(Error::DeviceProfile(_))
                ),
                "accepted {name:?} = {value:?}"
            );
        }
    }

    #[test]
    fn the_engine_binding_reports_a_second_configuration_rather_than_overwriting() {
        let mut e = Engine::new().unwrap();
        e.configure_soc_node("family", "GENERIC-SOC").unwrap();
        assert!(matches!(
            e.configure_soc_node("family", "GENERIC-SOC"),
            Err(Error::DeviceProfile(_))
        ));
        // A different node is still available.
        e.configure_soc_node("machine", "qcom").unwrap();
    }
}

#[cfg(test)]
mod inet6_tests {
    use super::*;

    fn interface(name: &str) -> Inet6Interface {
        Inet6Interface {
            address: [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            index: 2,
            prefix_len: 64,
            scope: 0x20,
            flags: 0x80,
            name: name.into(),
        }
    }

    #[test]
    fn an_unbound_table_stays_unmodeled_rather_than_reporting_an_empty_one() {
        let store = Store::default();
        assert_eq!(store.if_inet6(), None);
    }

    #[test]
    fn a_bound_table_prints_one_fixed_width_row_per_interface() {
        let mut store = Store::default();
        store
            .bind_inet6(vec![interface("wlan0"), interface("lo")])
            .unwrap();
        let text = String::from_utf8(store.if_inet6().unwrap()).unwrap();
        let rows: Vec<_> = text.lines().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            "fe800000000000000000000000000001 02 40 20 00000080 wlan0"
        );
        assert!(rows[1].ends_with(" lo"));
    }

    #[test]
    fn the_table_cannot_be_rebound_and_invalid_rows_are_rejected() {
        let mut store = Store::default();
        store.bind_inet6(vec![interface("wlan0")]).unwrap();
        assert!(matches!(
            store.bind_inet6(vec![interface("lo")]),
            Err(Error::DeviceProfile(_))
        ));

        let mut store = Store::default();
        for bad in [
            Inet6Interface {
                name: String::new(),
                ..interface("x")
            },
            Inet6Interface {
                name: "a/b".into(),
                ..interface("x")
            },
            Inet6Interface {
                name: "a b".into(),
                ..interface("x")
            },
            Inet6Interface {
                prefix_len: 129,
                ..interface("x")
            },
        ] {
            assert!(
                matches!(store.bind_inet6(vec![bad]), Err(Error::DeviceProfile(_))),
                "accepted an invalid interface row"
            );
        }
    }
}

#[cfg(test)]
impl Store {
    pub(crate) fn test_value(&mut self, value: &str) -> Result<(), Error> {
        self.test_property("key", value)
    }

    pub(crate) fn test_property(&mut self, name: &'static str, value: &str) -> Result<(), Error> {
        self.insert(name, value.into())
    }
}
