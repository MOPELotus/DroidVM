# Vendored unicorn-engine-sys

Source: crates.io `unicorn-engine-sys` **2.1.5**, extracted from the published
`unicorn-engine-sys-2.1.5.crate` archive (not from a modified registry source tree).

- Download: https://static.crates.io/crates/unicorn-engine-sys/unicorn-engine-sys-2.1.5.crate
- Upstream: https://github.com/unicorn-engine/unicorn
- Upstream revision from `.cargo_vcs_info.json`: `9efb73db65a789def3a0c2a5e3c6825660cc92b1`
- Archive SHA-256: `685282714d35a6fbfed0ae14d81bb11c91838bc7a165cac778321679a7bb91d8`

Original license files are preserved: `COPYING`, `COPYING.LGPL2`, `COPYING_GLIB`,
and notices in individual source files. See these files for license terms.

Local changes:

1. `CMakeLists.txt`: keep `TARGET_LIST` as a target list and pass it explicitly
   as `--target-list=${TARGET_LIST}` to QEMU configure.
2. `cmake/bundle_static.cmake`: on Windows, copy the bundled static library to
   `unicorn.o` using `copy_if_different`, avoiding symlink privileges. Other
   platforms retain the upstream symlink behavior.
3. `.gitignore`: retain the published crate's `Cargo.lock`. Root ignore rules
   also retain QEMU's `target` source directory and `COPYING.LIB`; root Git
   attributes preserve LF line endings for the vendored Unix scripts.

4. `build.rs`: watch sources relative to `CARGO_MANIFEST_DIR`, which is already
   the vendored crate root. Walking three parents up watched nonexistent workspace
   files and caused every Cargo invocation to rerun the native build.

The root `[patch.crates-io]` selects this copy. The workspace enables only the
`arch_aarch64` guest architecture; the host remains x86_64 Windows GNU.
