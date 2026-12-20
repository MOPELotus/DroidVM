//! Launch one pinned APK through the default process lifecycle.
//! Append `--framework-arsc PATH` to load an explicit Android 16
//! `resources.arsc` snapshot from the SDK's `android.jar`.
//! `apk_path`, `apk_library_dir`, `data_dir`, `empty_directories`, `writable_directories` and Java `class_path` in
//! `launch_guest.json` accept `{package}` for the verified manifest package.
use anyhow::{ensure, Context, Result};
use droidvm_emu::{Engine, JavaStartupInputs, QueueBuild};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};

// An omitted key leaves this guest input unavailable. Explicit JSON null
// represents a successful lookup of a missing Settings.Global value.
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum WalSetting {
    Bound(Option<String>),
    #[default]
    #[serde(skip)]
    Unbound,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChoreographerInputs {
    vsync: Option<bool>,
    frame_time: Option<bool>,
    skip_warning: Option<i32>,
    refresh_rate_hz: f32,
    fps_divisor: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LauncherInputs {
    package_restart_query_disabled_by_default: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BroadcastInputs {
    local_launcher_service: Option<LauncherInputs>,
    require_explicit_export: bool,
    all_user_sticky_actions: Vec<String>,
    current_user_sticky_actions: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Guest {
    uncached_broadcast_registry: Option<BroadcastInputs>,
    local_service_start: Option<droidvm_emu::service_start::StartPolicy>,
    choreographer: Option<ChoreographerInputs>,
    message_queue_tail_tracking: Option<bool>,
    apk_path: String,
    apk_library_dir: Option<String>,
    data_dir: String,
    empty_directories: Vec<String>,
    #[serde(default)]
    writable_directories: Vec<String>,
    #[serde(default)]
    filesystem_statistics: std::collections::BTreeMap<String, droidvm_emu::FilesystemStatistics>,
    application_uid: u32,
    application_gid: Option<u32>,
    primary_storage_path: Option<String>,
    proc_version: Option<String>,
    running_app_processes: Option<Vec<droidvm_emu::RunningAppProcess>>,
    #[serde(default)]
    proc_self_files: std::collections::BTreeMap<String, String>,
    ipc_cache_flags: Option<droidvm_emu::IpcCacheFlags>,
    debug_store_enabled: bool,
    concurrent_open_helper: Option<bool>,
    #[serde(default)]
    sqlite_compatibility_wal_flags: WalSetting,
    use_round_icon: Option<bool>,
    user_unlocking_or_unlocked: Option<bool>,
    panel_density: Option<i32>,
    emulator_density: Option<i32>,
    hardware_timeout: Option<i32>,
    service_cache_slots: i32,
    build_debuggable: Option<bool>,
    app_trace_enabled: Option<bool>,
    activity_manager_trace_enabled: Option<bool>,
    perfetto_sdk_tracing_v2: Option<bool>,
    database_trace_enabled: Option<bool>,
    #[serde(default)]
    detached_cached_binders: Vec<DetachedBinder>,
    activity_cache_index: Option<i32>,
    launcher_apps_cache_index: Option<i32>,
    user_manager_cache_index: Option<i32>,
    missing_appops_cache_index: Option<i32>,
    #[serde(default)]
    provider_callbacks: bool,
    force_legacy: bool,
    force_concurrent: Option<bool>,
    robolectric_present: Option<bool>,
    realtime_ms: u64,
    monotonic_ms: u64,
    timezone_seconds: Option<i32>,
    timezone_name: Option<String>,
    format_locale: String,
    #[serde(with = "Startup")]
    java: JavaStartupInputs,
}

#[derive(Deserialize)]
#[serde(remote = "JavaStartupInputs", deny_unknown_fields)]
struct Startup {
    boot_class_path: Vec<String>,
    class_path: Vec<String>,
    art_root: Option<String>,
    vm_version: String,
    user_name: Option<String>,
    os_arch: String,
    os_name: String,
    os_version: String,
    icu_library_version: String,
    icu_unicode_version: String,
    icu_cldr_version: String,
    user_dir: String,
    zlib_version: String,
    openssl_version: String,
    library_path: Option<String>,
    runtime_properties: Option<Vec<String>>,
}

fn digest(mut src: impl Read) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut src, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn load(apk: &Path, expected: &str, package: &str, device: &Path) -> Result<Engine> {
    let hash = digest(fs::File::open(apk).context("open APK")?).context("hash APK")?;
    ensure!(
        hash.eq_ignore_ascii_case(expected),
        "APK SHA-256 mismatch: expected {expected}, found {hash}"
    );
    let mut archive = droidvm_apk::open_unique(fs::File::open(apk)?).context("open_unique")?;
    let (actual, _) =
        droidvm_apk::application_loader(&mut archive).context("application_loader")?;
    ensure!(
        actual == package,
        "manifest package mismatch: expected {package}, found {actual}"
    );
    let dex = archive.by_name("classes.dex").context("open classes.dex")?;
    ensure!(
        dex.size() <= 128 * 1024 * 1024,
        "classes.dex exceeds runtime size limit"
    );
    let dex_hash = digest(dex.take(128 * 1024 * 1024 + 1)).context("hash classes.dex")?;
    let device_hash = digest(fs::File::open(device).context("open device JSON")?)?;
    let dir = tempfile::tempdir()?;
    let contract = dir.path().join("contract.json");
    // No pinned method declarations. Resolve guest classes lazily from the
    // verified archive, including application classes in secondary DEX files.
    fs::write(
        &contract,
        serde_json::to_vec(&json!({
            "schema":1,"coverage":"lifecycle","apk_sha256":hash,
            "dex":"classes.dex","dex_sha256":dex_hash,"classes":[]
        }))?,
    )?;
    fs::write(
        dir.path().join("profile.json"),
        serde_json::to_vec(&json!({
            "schema":1,"package":package,"apk_sha256":hash,"device_sha256":device_hash
        }))?,
    )?;
    Engine::from_profile(&contract, apk, device).context("Engine::from_profile")
}

fn configure_guest(e: &mut Engine, g: &Guest, package: &str) -> Result<()> {
    for (path, stats) in &g.filesystem_statistics {
        e.configure_filesystem_statistics(path, *stats)
            .context("configure_filesystem_statistics")?;
    }
    if let Some(rows) = &g.running_app_processes {
        e.configure_running_app_processes(rows.clone())?;
    }
    for (path, text) in &g.proc_self_files {
        e.configure_guest_proc_file(path.as_bytes(), text.as_bytes())?;
    }
    if let Some(line) = &g.proc_version {
        e.configure_proc_version(line)?;
    }
    e.configure_application_uid(g.application_uid)
        .context("configure_application_uid")?;
    if let Some(gid) = g.application_gid {
        e.configure_application_gid(gid)?;
    }
    if let Some(path) = &g.primary_storage_path {
        let user = e
            .application_user_id()
            .context("primary volume requires an application user")?;
        e.configure_primary_storage(package, user, path)
            .context("configure_primary_storage")?;
    }
    if let Some(unlocked) = g.user_unlocking_or_unlocked {
        e.configure_guest_user_unlocking_or_unlocked(unlocked)?;
    }
    e.configure_debug_store_enabled(g.debug_store_enabled)
        .context("configure_debug_store_enabled")?;
    if let Some(flags) = g.ipc_cache_flags {
        e.configure_ipc_cache_flags(flags)?;
    }
    if let WalSetting::Bound(value) = &g.sqlite_compatibility_wal_flags {
        e.configure_sqlite_compatibility_wal_flags(value.as_deref())?;
    }
    if let Some(enabled) = g.concurrent_open_helper {
        e.configure_concurrent_open_helper(enabled)?;
    }
    if let Some(enabled) = g.use_round_icon {
        e.configure_use_round_icon(enabled)
            .context("configure_use_round_icon")?;
    }
    e.configure_display_properties(g.panel_density, g.emulator_density)
        .context("configure_display_properties")?;
    e.configure_hardware_timeout(g.hardware_timeout)
        .context("configure_hardware_timeout")?;
    e.configure_service_cache_slots(g.service_cache_slots)
        .context("configure_service_cache_slots")?;
    if let Some(c) = &g.choreographer {
        e.configure_choreographer_properties(c.vsync, c.frame_time, c.skip_warning)?;
        e.configure_choreographer_timing(c.refresh_rate_hz, c.fps_divisor)?;
    }
    if let Some(enabled) = g.message_queue_tail_tracking {
        e.configure_message_queue_tail_tracking(enabled)?;
    }
    if let Some(enabled) = g.activity_manager_trace_enabled {
        e.configure_activity_manager_trace_enabled(enabled)?;
    }
    if let Some(enabled) = g.app_trace_enabled {
        e.configure_app_trace_enabled(enabled)?;
    }
    if let Some(enabled) = g.perfetto_sdk_tracing_v2 {
        e.configure_perfetto_sdk_tracing_v2(enabled)?;
    }
    if let Some(enabled) = g.database_trace_enabled {
        e.configure_database_trace_enabled(enabled)?;
    }
    if let Some(debuggable) = g.build_debuggable {
        e.configure_build_debuggable(debuggable)?;
    }
    if let Some(slot) = g.activity_cache_index {
        e.bind_activity_service(slot)?;
    }
    if let Some(slot) = g.launcher_apps_cache_index {
        e.bind_launcher_apps_service(slot)?;
    }
    if let Some(slot) = g.user_manager_cache_index {
        e.bind_user_manager_service(slot)?;
    }
    if let Some(slot) = g.missing_appops_cache_index {
        e.bind_cached_service_index("appops", slot)?;
        e.register_missing_cached_service("appops")?;
    }
    e.configure_queue_mode(
        QueueBuild::Combined {
            force_legacy: Some(g.force_legacy),
            force_concurrent: g.force_concurrent,
            robolectric_present: g.robolectric_present,
        },
        Some(Some(package)),
    )
    .context("configure_queue_mode")?;
    configure_guest_time(e, g)?;
    e.bind_java_startup(&g.java).context("bind_java_startup")?;
    Ok(())
}

fn configure_guest_time(e: &mut Engine, g: &Guest) -> Result<()> {
    e.configure_clock(
        Duration::from_millis(g.realtime_ms),
        Duration::from_millis(g.monotonic_ms),
    )
    .context("configure_clock")?;
    match (g.timezone_seconds, g.timezone_name.as_deref()) {
        (Some(seconds), None) => e.configure_guest_fixed_timezone(seconds)?,
        (None, Some(name)) => e.configure_guest_named_timezone(name)?,
        _ => anyhow::bail!("expected exactly one of timezone_seconds and timezone_name"),
    }
    e.configure_java_format_locale(&g.format_locale)
        .context("configure_java_format_locale")?;
    Ok(())
}

fn framework_path(args: &[OsString]) -> Result<Option<&Path>> {
    match args {
        [] => Ok(None),
        [flag, path] if flag == "--framework-arsc" && !path.is_empty() => Ok(Some(Path::new(path))),
        _ => anyhow::bail!("expected --framework-arsc PATH after GUEST_JSON"),
    }
}

fn install_framework(e: &mut Engine, loader: u64, path: &Path) -> Result<()> {
    // Match the decoder limit in droidvm-apk/src/resources/framework.rs.
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .context("open framework resources.arsc")?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .context("read framework resources.arsc")?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "framework resources.arsc exceeds 64 MiB"
    );
    e.install_framework_resources(loader, &bytes)
        .context("install_framework_resources")
}

fn run(
    mut e: Engine,
    mut g: Guest,
    package: &str,
    framework: Option<&Path>,
    sqlite: Option<(&Path, &str)>,
) -> Result<Engine> {
    let expand = |s: &str| s.replace("{package}", package);
    let apk = expand(&g.apk_path);
    let data = expand(&g.data_dir);
    let native = g.apk_library_dir.as_deref().map(expand);
    for path in &mut g.java.class_path {
        *path = expand(path);
    }
    configure_guest(&mut e, &g, package)?;
    for path in g.empty_directories {
        e.mount_read_only(expand(&path).as_bytes(), [])
            .context("mount_read_only")?;
    }
    for path in g.writable_directories {
        e.mount_writable(expand(&path).as_bytes())
            .context("mount_writable")?;
    }
    e.mount_apk_snapshot(&apk).context("mount_apk_snapshot")?;
    if let Some(dir) = &native {
        let count = e
            .mount_apk_libraries(dir.as_bytes())
            .context("mount_apk_libraries")?;
        println!("Mounted {count} ARM64 library entries from the verified APK");
    }
    e.prepare_main_looper().context("prepare_main_looper")?;
    let at = e
        .new_detached_activity_thread()
        .context("new_detached_activity_thread")?;
    e.attach_activity_thread(at)
        .context("attach_activity_thread")?;
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat(&apk, native.as_deref(), &data)
        .context("open_installed_path_class_loader_without_oat")?;
    e.bind_apk_class_loader(loader, dex)
        .context("bind_apk_class_loader")?;
    if native.is_some() {
        e.enable_installed_jni_loading(loader)
            .context("enable_installed_jni_loading")?;
    }
    // Bind the primary loader while the VM is still fresh. The independent
    // SQLite image uses its own digest and is never added to the APK path.
    if let Some((path, hash)) = sqlite {
        install_sqlite(&mut e, path, hash)?;
    }
    if let Some(path) = framework {
        install_framework(&mut e, loader, path)?;
    }
    let pkg = e
        .bind_primary_application(at, loader)
        .context("bind_primary_application")?;
    let context = e
        .new_detached_context(at, pkg, 0)
        .context("new_detached_context")?;
    e.initialize_default_instrumentation(at, pkg, context)
        .context("initialize_default_instrumentation")?;
    let app = e
        .instantiate_package_application(pkg)
        .context("instantiate_package_application")?;
    e.attach_application_context(app, context)
        .context("attach_application_context")?;
    e.publish_primary_application(at, pkg, context, app)
        .context("publish_primary_application")?;
    install_services(
        &mut e,
        g.uncached_broadcast_registry.as_ref(),
        &g.detached_cached_binders,
    )?;
    if let Some(ref policy) = g.local_service_start {
        e.configure_local_service_start(policy.clone())
            .context("configure_local_service_start")?;
    }
    if g.provider_callbacks {
        let callbacks = e
            .call_primary_provider_callbacks(pkg)
            .context("call_primary_provider_callbacks")?;
        println!("{} local provider attachments returned", callbacks.len());
    }
    let result = e.call_application_on_create(app);
    report_local_services(&e);
    result.context("call_application_on_create")?;
    Ok(e)
}

fn install_services(
    e: &mut Engine,
    inputs: Option<&BroadcastInputs>,
    detached: &[DetachedBinder],
) -> Result<()> {
    let launcher = inputs.and_then(|v| v.local_launcher_service.as_ref());
    ensure!(
        launcher.is_none()
            || !detached
                .iter()
                .any(|v| matches!(v, DetachedBinder::LauncherApps)),
        "launcherapps cannot be both local and detached"
    );
    let binders = detached_binders(e, detached)?;
    if let Some(inputs) = inputs {
        let actions = |names: &[String]| names.iter().map(|s| s.encode_utf16().collect()).collect();
        let sticky = droidvm_emu::broadcast::registry::StickyActions {
            all_users: actions(&inputs.all_user_sticky_actions),
            current_user: actions(&inputs.current_user_sticky_actions),
        };
        if let Some(config) = launcher {
            e.install_local_broadcast_and_launcher_services(
                inputs.require_explicit_export,
                sticky,
                &binders,
                config.package_restart_query_disabled_by_default,
            )
        } else {
            e.install_local_broadcast_service_with_binders(
                inputs.require_explicit_export,
                sticky,
                &binders,
            )
        }
        .context("install_local_broadcast_service")?;
    } else if !binders.is_empty() {
        e.init_binder_service_cache(&binders)?;
    }
    Ok(())
}

fn report_local_services(e: &Engine) {
    if let Some(subscriptions) = e.local_launcher_subscriptions() {
        println!(
            "{} local launcher listeners registered",
            subscriptions.listeners().len()
        );
    }
    if let Some(registry) = e.local_broadcast_registry() {
        println!(
            "{} local broadcast receivers registered",
            registry.receiver_count()
        );
    }
    if let Some(start) = e.pending_service_start() {
        println!(
            "pending local service {} startId={} deliveryCount={}",
            start.service, start.item.id, start.item.delivery_count
        );
        if let Some(stats) = &start.stats {
            println!(
                "local service procstats memoryFactor={} foregroundCount={} runCount={}",
                stats.foreground.memory_factor, stats.foreground.count, stats.running.count
            );
            if let Some(period) = stats.started {
                println!("local service startedCount={} processStartedServices={} startedUptimeMs={} callStart={}", period.count, stats.process_started_services, period.since_uptime_ms, start.call_start);
            }
        }
        if let Some(exec) = &start.execution {
            if let Some(lru) = exec.lru {
                println!(
                    "local service LRU sequence={} processSequence={} lastActivityMs={}",
                    lru.sequence, lru.process_sequence, lru.last_activity_uptime_ms
                );
            }
            println!(
                "local service executeNesting={} timeout={:?}",
                exec.execute_nesting, exec.timeout
            );
        }
        if let Some(state) = &start.bring_up {
            if let Some(work) = &state.hibernation_check {
                println!(
                    "local package hibernation check queued package={} user={} whenMs={}",
                    work.package, work.user_id, work.when_ms
                );
            }
            println!(
                "local service bring-up stopped={} firstLaunch={} startElapsedNs={:?}",
                state.was_stopped, state.first_launch, state.start_elapsed_ns
            );
        }
        if let Some(work) = &start.battery_start {
            println!("local battery service start queued uid={} package={} service={} elapsedMs={} uptimeMs={} whenMs={}",work.uid,work.package,work.service,work.elapsed_realtime_ms,work.uptime_ms,work.when_ms);
        }
        if let Some(outcome) = &start.statsd {
            use droidvm_emu::service_start::ServiceStateWrite;
            match outcome {
                ServiceStateWrite::Queued { atom_id, payload, depth_after } =>
                    println!("local service statsd queued atom={atom_id} bytes={} depth={depth_after}", payload.len()),
                ServiceStateWrite::Dropped { atom_id, error, elapsed_realtime_ns } =>
                    println!("local service statsd dropped atom={atom_id} error={error} elapsedNs={elapsed_realtime_ns}"),
            }
        }
        if let Some(op) = &start.operation {
            println!(
                "local service OP_START_FOREGROUND uidState={} wallTimeMs={} outcome={:?}",
                op.uid_state, op.wall_time_ms, op.outcome
            );
        }
    }
}

#[test]
fn database_trace_input_is_optional_and_independent_of_app_tracing() -> Result<()> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    assert_eq!(config["database_trace_enabled"], false);
    for input in [None, Some(true), Some(false)] {
        config
            .as_object_mut()
            .unwrap()
            .remove("database_trace_enabled");
        if let Some(enabled) = input {
            config["database_trace_enabled"] = json!(enabled);
        }
        let guest: Guest = serde_json::from_value(config.clone())?;
        assert_eq!(guest.database_trace_enabled, input);
        let mut e = Engine::new()?;
        configure_guest(&mut e, &guest, "org.example.trace")?;
        assert_eq!(
            e.configure_database_trace_enabled(true).is_err(),
            input.is_some()
        );
    }
    Ok(())
}

fn install_sqlite(engine: &mut Engine, path: &Path, expected: &str) -> Result<()> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    ensure!(
        expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()),
        "expected SQLite SHA-256"
    );
    let mut hash = [0u8; 32];
    for (index, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&expected[index * 2..index * 2 + 2], 16)?;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "SQLite library exceeds 16 MiB");
    engine
        .install_sqlite_library(&bytes, &hash)
        .context("install_sqlite_library")
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [apk, sha, package, device, config, extra @ ..] = args.as_slice() else {
        anyhow::bail!(
            "usage: launch_apk APK SHA256 PACKAGE DEVICE_JSON GUEST_JSON [--framework-arsc PATH] [--sqlite-library PATH SHA256]"
        );
    };
    let (extra, sqlite) = match extra {
        [other @ .., flag, path, hash] if flag == "--sqlite-library" && !path.is_empty() => (
            other,
            Some((
                Path::new(path),
                hash.to_str().context("invalid SQLite digest")?,
            )),
        ),
        other => (other, None),
    };
    let framework = framework_path(extra)?;
    let package = package.to_str().context("invalid package name")?;
    let sha = sha.to_str().context("invalid digest")?;
    let g = serde_json::from_slice(&fs::read(config).context("read guest JSON")?)
        .context("parse guest JSON")?;
    let e = load(Path::new(apk), sha, package, Path::new(device))?;
    let mut e = run(e, g, package, framework, sqlite)?;
    println!("{package} {sha} Application.onCreate returned");
    if e.pending_java_threads() != 0 {
        let completed = e
            .run_pending_java_threads(32)
            .context("run_pending_java_threads")?;
        println!("{completed} Java threads completed");
        anyhow::ensure!(
            e.pending_java_threads() == 0,
            "Java thread budget exhausted"
        );
    }
    e.drain_guest_preference_writes()
        .context("drain_guest_preference_writes")?;
    Ok(())
}

#[test]
fn frame_inputs_require_a_rate_and_divisor_and_bind_only_when_provided() -> Result<()> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    let mut e = Engine::new()?;
    let guest: Guest = serde_json::from_value(config.clone())?;
    configure_guest(&mut e, &guest, "org.example.frames")?;
    e.configure_choreographer_properties(None, None, None)?;
    e.configure_choreographer_timing(60.0, 1)?;
    e.configure_message_queue_tail_tracking(false)?;
    config["choreographer"] = json!({"vsync": false, "refresh_rate_hz": 120.0});
    assert!(serde_json::from_value::<Guest>(config.clone()).is_err());
    config["choreographer"]["fps_divisor"] = json!(2);
    config["message_queue_tail_tracking"] = json!(true);
    let guest = serde_json::from_value(config)?;
    let mut e = Engine::new()?;
    configure_guest(&mut e, &guest, "org.example.frames")?;
    assert!(e
        .configure_choreographer_properties(None, None, None)
        .is_err());
    assert!(e.configure_choreographer_timing(60.0, 1).is_err());
    assert!(e.configure_message_queue_tail_tracking(false).is_err());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framework_snapshot_requires_an_explicit_flag_and_one_path() {
        let flag = OsString::from("--framework-arsc");
        let path = OsString::from("sdk/resources.arsc");
        assert_eq!(framework_path(&[]).unwrap(), None);
        assert_eq!(
            framework_path(&[flag.clone(), path.clone()]).unwrap(),
            Some(Path::new("sdk/resources.arsc"))
        );
        for args in [
            vec![flag.clone()],
            vec![flag.clone(), OsString::new()],
            vec![path.clone()],
            vec!["--unknown".into(), path.clone()],
            vec![flag, path.clone(), path],
        ] {
            assert!(framework_path(&args).is_err());
        }
    }

    #[test]
    fn wal_setting_distinguishes_missing_binding_from_absent_key_and_text() {
        let mut sample: serde_json::Value =
            serde_json::from_str(include_str!("launch_guest.json")).unwrap();
        let field = "sqlite_compatibility_wal_flags";
        let read = |v: &serde_json::Value| {
            serde_json::from_value::<Guest>(v.clone()).map(|g| g.sqlite_compatibility_wal_flags)
        };
        assert!(matches!(read(&sample).unwrap(), WalSetting::Bound(None)));
        sample.as_object_mut().unwrap().remove(field);
        assert!(matches!(read(&sample).unwrap(), WalSetting::Unbound));
        sample[field] = json!("legacy_compatibility_wal_enabled=true");
        assert!(
            matches!(read(&sample).unwrap(),WalSetting::Bound(Some(v)) if v=="legacy_compatibility_wal_enabled=true")
        );
        sample[field] = json!(false);
        assert!(read(&sample).is_err());
    }
}

#[test]
fn filesystem_statistics_are_optional_complete_and_bound_to_absolute_paths() -> Result<()> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    config
        .as_object_mut()
        .unwrap()
        .remove("filesystem_statistics");
    assert!(serde_json::from_value::<Guest>(config.clone())?
        .filesystem_statistics
        .is_empty());
    let stats = json!({
        "magic":61267, "block_size":65536, "blocks":1048576, "free_blocks":524288,
        "available_blocks":500000, "files":262144, "free_files":196608,
        "name_length":255, "fragment_size":4096, "flags":0
    });
    config["filesystem_statistics"] = json!({"data":stats});
    let guest: Guest = serde_json::from_value(config.clone())?;
    let mut e = Engine::new()?;
    assert!(configure_guest(&mut e, &guest, "org.example.storage").is_err());
    config["filesystem_statistics"] = json!({"/data":stats});
    let guest: Guest = serde_json::from_value(config.clone())?;
    configure_guest(&mut e, &guest, "org.example.storage")?;
    assert_eq!(guest.filesystem_statistics["/data"].fragment_size, 4096);
    config["filesystem_statistics"]["/data"]
        .as_object_mut()
        .unwrap()
        .remove("fragment_size");
    assert!(serde_json::from_value::<Guest>(config).is_err());
    Ok(())
}

#[test]
fn uncached_broadcast_registry_requires_a_complete_snapshot_when_supplied() -> Result<()> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    assert!(serde_json::from_value::<Guest>(config.clone())?
        .uncached_broadcast_registry
        .is_none());
    let key = "uncached_broadcast_registry";
    config[key] = serde_json::json!({
        "require_explicit_export":true,"all_user_sticky_actions":[],"current_user_sticky_actions":[]
    });
    assert!(serde_json::from_value::<Guest>(config.clone())?
        .uncached_broadcast_registry
        .is_some());
    for field in [
        "require_explicit_export",
        "all_user_sticky_actions",
        "current_user_sticky_actions",
    ] {
        let mut incomplete = config.clone();
        incomplete[key].as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Guest>(incomplete).is_err());
    }
    Ok(())
}

#[test]
fn local_service_start_requires_explicit_process_and_policy_inputs() -> Result<()> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    assert!(serde_json::from_value::<Guest>(config.clone())?
        .local_service_start
        .is_none());
    let key = "local_service_start";
    config[key] = serde_json::json!({
        "caller":{"package":"example.app","uid":10000,"uid_state":2,"process_state":2,
        "background_sched_group":false,"uid_active":true,"user_exists":true},
        "service":"example.app.Upload","alias_count":0,"intent_firewall_service_rules":0,
        "start_foreground_op":"default","package_frozen":false,"permissions_review_required":false
    });
    assert!(serde_json::from_value::<Guest>(config.clone())?
        .local_service_start
        .is_some());
    for caller in [false, true] {
        let input = if caller {
            &config[key]["caller"]
        } else {
            &config[key]
        };
        for field in input.as_object().unwrap().keys() {
            let mut missing = config.clone();
            let target = if caller {
                &mut missing[key]["caller"]
            } else {
                &mut missing[key]
            };
            target.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Guest>(missing).is_err(), "{field}");
        }
    }
    let memory = "process_memory";
    for invalid in [
        serde_json::json!({"state":"measured","pressure":"normal"}),
        serde_json::json!({"state":"measured","screen_on":true}),
        serde_json::json!({"state":"measured","screen_on":false,"pressure":"unknown"}),
        serde_json::json!({"state":"unset","screen_on":true}),
    ] {
        config[key][memory] = invalid;
        assert!(serde_json::from_value::<Guest>(config.clone()).is_err());
    }
    config[key][memory] =
        serde_json::json!({"state":"measured","pressure":"normal","screen_on":true});
    assert!(serde_json::from_value::<Guest>(config.clone())?
        .local_service_start
        .unwrap()
        .process_memory
        .is_some());
    config[key]["start_foreground_op"] = "unbound".into();
    assert!(serde_json::from_value::<Guest>(config).is_err());
    Ok(())
}

#[test]
fn primary_storage_requires_an_explicit_package_scoped_response() -> Result<()> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    let guest: Guest = serde_json::from_value(config.clone())?;
    assert!(guest.primary_storage_path.is_none());
    config["primary_storage_path"] = json!("/storage/emulated/0");
    let guest: Guest = serde_json::from_value(config)?;
    let mut e = Engine::new()?;
    let error = configure_guest(&mut e, &guest, "org.example.unbound").unwrap_err();
    assert_eq!(error.to_string(), "configure_primary_storage");
    Ok(())
}

// Explicit guest Binder objects without attached owners. These exercise
// Stub.asInterface proxy construction and never handle remote requests.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum DetachedBinder {
    LauncherApps,
    User,
}

fn detached_binders(e: &mut Engine, inputs: &[DetachedBinder]) -> Result<Vec<(u64, u64)>> {
    let mut names = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for input in inputs {
        let (name, descriptor) = match input {
            DetachedBinder::LauncherApps => ("launcherapps", "android.content.pm.ILauncherApps"),
            DetachedBinder::User => ("user", "android.os.IUserManager"),
        };
        ensure!(names.insert(name), "duplicate detached Binder");
        let key = e.new_string(name)?;
        let desc = e.new_string(descriptor)?;
        entries.push((key, e.new_local_binder(desc)?));
    }
    Ok(entries)
}

#[test]
fn detached_binders_are_explicit_and_cannot_replace_activity() -> Result<()> {
    let guest: Guest = serde_json::from_str(include_str!("launch_guest.json"))?;
    assert!(guest.detached_cached_binders.is_empty());
    assert!(guest.launcher_apps_cache_index.is_none());
    assert!(serde_json::from_str::<DetachedBinder>(r#""activity""#).is_err());
    let inputs: Vec<DetachedBinder> = serde_json::from_str(r#"["launcherapps","user"]"#)?;
    assert_eq!(inputs.len(), 2);
    Ok(())
}

#[test]
fn local_launcher_requires_the_restart_flag_and_a_unique_binder() -> Result<()> {
    let mut json: serde_json::Value = serde_json::from_str(include_str!("launch_guest.json"))?;
    json["uncached_broadcast_registry"] = json!({"require_explicit_export":true,"all_user_sticky_actions":[],"current_user_sticky_actions":[],"local_launcher_service":{}});
    assert!(serde_json::from_value::<Guest>(json.clone()).is_err());
    json["uncached_broadcast_registry"]["local_launcher_service"]
        ["package_restart_query_disabled_by_default"] = json!(false);
    json["detached_cached_binders"] = json!(["launcherapps"]);
    let guest: Guest = serde_json::from_value(json)?;
    let mut e = Engine::new()?;
    let error = install_services(
        &mut e,
        guest.uncached_broadcast_registry.as_ref(),
        &guest.detached_cached_binders,
    )
    .unwrap_err();
    assert!(error.to_string().contains("both local and detached"));
    assert!(e.local_launcher_subscriptions().is_none());
    Ok(())
}

#[test]
fn guest_time_requires_one_explicit_timezone() -> Result<()> {
    let mut g: Guest = serde_json::from_str(include_str!("launch_guest.json"))?;
    let mut e = Engine::new()?;
    configure_guest_time(&mut e, &g)?;
    g.timezone_name = Some("America/New_York".into());
    assert!(configure_guest_time(&mut e, &g).is_err());
    g.timezone_seconds = None;
    configure_guest_time(&mut e, &g)?;
    assert_eq!(e.guest_timezone_offset(0)?, -18_000);
    g.timezone_name = None;
    assert!(configure_guest_time(&mut e, &g).is_err());
    Ok(())
}
