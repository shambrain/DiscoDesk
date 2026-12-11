# Third-party notices

**Generated:** 2026-12-11  
**Tool:** `cargo-deny 0.22.1`  
**Scope:** `x86_64-pc-windows-msvc` (the only shipped target; see `deny.toml`).
**Source of truth:** `Cargo.lock` (committed) and `deny.toml`.

Licences of the third-party **Rust crates** linked into the DiscoDesk workspace,
generated from the dependency graph. This file is not maintained by hand.

Regenerate with:

```powershell
cargo deny list
```

## Licence policy

The allow list lives in `deny.toml`. Everything not explicitly allowed is refused,
including AGPL/GPL/LGPL, CDDL, EPL, OSL, SSPL and every CC-BY-NC variant.
`cargo deny check all` enforces this in CI.

## Rust crates by licence
### 0BSD (1)

- `adler2@2.0.1`

### Apache-2.0 (219)

- `adler2@2.0.1`
- `allocator-api2@0.2.22`
- `anstyle@1.0.14`
- `anyhow@1.0.105`
- `arrayvec@0.7.9`
- `autocfg@1.5.1`
- `aws-lc-rs@1.19.0`
- `aws-lc-sys@0.47.0`
- `base64@0.23.1`
- `base64ct@1.8.3`
- `bit-set@0.10.0`
- `bit-set@0.8.0`
- `bit-vec@0.8.0`
- `bit-vec@0.9.1`
- `bitflags@2.13.2`
- `block-buffer@0.12.1`
- `bytemuck@1.25.2`
- `bytemuck_derive@1.12.1`
- `camino@1.2.6`
- `cargo-platform@0.1.9`
- `cargo_toml@1.0.1`
- `cc@1.12.0`
- `cfg-if@1.0.5`
- `clap@4.6.10`
- `clap_builder@4.6.10`
- `clap_derive@4.6.9`
- `clap_lex@1.1.2`
- `cmake@0.1.58`
- `codespan-reporting@0.13.1`
- `const-oid@0.10.3`
- `cookie@0.18.3`
- `cpufeatures@0.3.1`
- `crc32fast@1.5.6`
- `crossbeam-channel@0.5.17`
- `crossbeam-utils@0.8.23`
- `crypto-common@0.2.2`
- `ctor@1.0.14`
- `der@0.8.3`
- `deranged@0.5.9`
- `digest@0.11.3`
- `dirs@7.0.0`
- `dirs-sys@0.5.0`
- `displaydoc@0.2.7`
- `document-features@0.2.12`
- `dpi@0.1.2`
- `dtoa@1.0.11`
- `dunce@1.0.5`
- `dyn-clone@1.0.20`
- `equivalent@1.0.3`
- `erased-serde@0.4.11`
- `fastrand@2.5.0`
- `fdeflate@0.3.7`
- `find-msvc-tools@0.1.16`
- `flate2@1.1.11`
- `fnv@1.0.7`
- `form_urlencoded@1.2.3`
- `getrandom@0.3.4`
- `getrandom@0.4.3`
- `glob@0.3.4`
- `gpu-allocator@0.28.0`
- `half@2.7.1`
- `hashbrown@0.12.3`
- `hashbrown@0.16.1`
- `hashbrown@0.17.2`
- `heck@0.5.0`
- `html5ever@0.39.0`
- `http@1.5.0`
- `httparse@1.10.1`
- `hybrid-array@0.4.15`
- `ident_case@1.0.1`
- `idna@1.1.0`
- `idna_adapter@1.2.2`
- `image@0.25.10`
- `image-webp@0.2.4`
- `indexmap@1.9.3`
- `indexmap@2.14.2`
- `itoa@1.0.19`
- `jobserver@0.1.35`
- `json-patch@4.2.0`
- `jsonptr@0.7.1`
- `keyboard-types@0.8.3`
- `lazy_static@1.5.1`
- `libc@0.2.191`
- `litrs@1.1.0`
- `lock_api@0.4.14`
- `log@0.4.35`
- `lzma-rust2@0.15.8`
- `markup5ever@0.39.0`
- `matrixmultiply@0.3.11`
- `mime@0.3.18`
- `miniz_oxide@0.8.9`
- `miniz_oxide@0.9.1`
- `moxcms@0.8.1`
- `muda@0.20.0`
- `naga@30.0.2`
- `naga-types@30.0.2`
- `native-tls@0.2.18`
- `ndarray@0.17.2`
- `num-complex@0.4.6`
- `num-conv@0.2.2`
- `num-integer@0.1.47`
- `num-traits@0.2.19`
- `once_cell@1.21.4`
- `ort@2.0.0-rc.15`
- `ort-sys@2.0.0-rc.15`
- `parking_lot@0.12.5`
- `parking_lot_core@0.9.12`
- `pem-rfc7468@1.0.0`
- `percent-encoding@2.3.2`
- `pin-project-lite@0.2.19`
- `png@0.18.1`
- `pollster@1.0.3`
- `powerfmt@0.2.1`
- `presser@0.3.1`
- `proc-macro2@1.0.107`
- `profiling@1.0.18`
- `pxfm@0.1.30`
- `quick-error@2.0.1`
- `quote@1.0.47`
- `range-alloc@0.1.5`
- `raw-window-handle@0.6.2`
- `rawpointer@0.2.1`
- `regex@1.13.2`
- `regex-automata@0.4.19`
- `regex-syntax@0.8.12`
- `renderdoc-sys@1.1.0`
- `rustc-hash@1.1.0`
- `rustc-hash@2.1.3`
- `rustc_version@0.4.1`
- `rustls@0.23.48`
- `rustls-pki-types@1.16.0`
- `scopeguard@1.2.0`
- `semver@1.0.28`
- `serde@1.0.230`
- `serde-untagged@0.1.9`
- `serde_core@1.0.230`
- `serde_derive@1.0.230`
- `serde_derive_internals@0.29.1`
- `serde_json@1.0.157`
- `serde_repr@0.1.21`
- `serde_spanned@1.1.3`
- `serde_with@3.25.0`
- `serde_with_macros@3.25.0`
- `serialize-to-javascript@0.1.2`
- `serialize-to-javascript-impl@0.1.2`
- `servo_arc@0.4.3`
- `sha2@0.11.3`
- `shlex@2.0.1`
- `siphasher@1.0.4`
- `smallvec@1.16.6`
- `softbuffer@0.4.8`
- `stable_deref_trait@1.2.1`
- `static_assertions@1.1.0`
- `static_vcruntime@3.0.0`
- `string_cache@0.9.0`
- `string_cache_codegen@0.6.1`
- `symlink@0.1.0`
- `syn@2.0.119`
- `syn@3.0.10`
- `tao@0.37.3`
- `tauri@2.12.7`
- `tauri-build@2.7.6`
- `tauri-codegen@2.7.6`
- `tauri-macros@2.7.6`
- `tauri-runtime@2.12.4`
- `tauri-runtime-wry@2.12.5`
- `tauri-utils@2.10.4`
- `tendril@0.5.1`
- `thiserror@2.0.21`
- `thiserror-impl@2.0.21`
- `thread_local@1.1.10`
- `time@0.3.55`
- `time-core@0.1.9`
- `time-macros@0.2.32`
- `toml@1.2.3+spec-1.1.0`
- `toml_datetime@1.1.3+spec-1.1.0`
- `toml_parser@1.1.7+spec-1.1.0`
- `toml_writer@1.2.0+spec-1.1.0`
- `typeid@1.0.3`
- `typenum@1.20.1`
- `unicode-ident@1.0.27`
- `unicode-segmentation@1.13.3`
- `unicode-width@0.2.3`
- `ureq@3.6.0`
- `ureq-proto@0.7.2`
- `url@2.5.9`
- `utf8-zero@0.8.1`
- `utf8_iter@1.1.0`
- `utf_types@1.0.0`
- `uuid@1.29.3`
- `version_check@0.9.5`
- `web-time@1.1.0`
- `web_atoms@0.2.6`
- `wgpu@30.0.2`
- `wgpu-core@30.0.2`
- `wgpu-core-deps-windows-linux-android@30.0.2`
- `wgpu-hal@30.0.2`
- `wgpu-naga-bridge@30.0.2`
- `wgpu-types@30.0.2`
- `window-vibrancy@0.8.1`
- `windows@0.62.2`
- `windows-collections@0.3.2`
- `windows-core@0.62.2`
- `windows-future@0.3.2`
- `windows-implement@0.60.2`
- `windows-interface@0.59.3`
- `windows-link@0.2.1`
- `windows-numerics@0.3.1`
- `windows-result@0.4.1`
- `windows-strings@0.5.1`
- `windows-sys@0.61.2`
- `windows-threading@0.2.1`
- `windows-version@0.1.7`
- `wry@0.57.4`
- `zerocopy@0.8.66`
- `zerocopy-derive@0.8.66`
- `zeroize@1.9.2`
- `zune-core@0.5.3`
- `zune-jpeg@0.5.15`

### BSD-2-Clause (2)

- `zerocopy@0.8.66`
- `zerocopy-derive@0.8.66`

### BSD-3-Clause (8)

- `alloc-no-stdlib@3.0.0`
- `alloc-stdlib@0.3.0`
- `aws-lc-sys@0.47.0`
- `brotli@9.1.3`
- `brotli-decompressor@6.4.0`
- `moxcms@0.8.1`
- `pxfm@0.1.30`
- `subtle@2.6.1`

### CC0-1.0 (1)

- `dunce@1.0.5`

### CDLA-Permissive-2.0 (2)

- `webpki-root-certs@1.0.12`
- `webpki-roots@1.0.12`

### ISC (7)

- `aws-lc-rs@1.19.0`
- `aws-lc-sys@0.47.0`
- `hmac-sha256@1.1.16`
- `libloading@0.8.9`
- `rustls@0.23.48`
- `rustls-webpki@0.103.17`
- `untrusted@0.9.0`

### MIT (270)

- `adler2@2.0.1`
- `aho-corasick@1.1.5`
- `allocator-api2@0.2.22`
- `anstyle@1.0.14`
- `anyhow@1.0.105`
- `arrayvec@0.7.9`
- `autocfg@1.5.1`
- `aws-lc-sys@0.47.0`
- `base64@0.23.1`
- `base64ct@1.8.3`
- `bit-set@0.10.0`
- `bit-set@0.8.0`
- `bit-vec@0.8.0`
- `bit-vec@0.9.1`
- `bitflags@2.13.2`
- `block-buffer@0.12.1`
- `brotli@9.1.3`
- `brotli-decompressor@6.4.0`
- `bytemuck@1.25.2`
- `bytemuck_derive@1.12.1`
- `byteorder@1.5.0`
- `byteorder-lite@0.1.0`
- `bytes@1.12.2`
- `camino@1.2.6`
- `cargo-platform@0.1.9`
- `cargo_metadata@0.19.2`
- `cargo_toml@1.0.1`
- `cc@1.12.0`
- `cfb@0.14.0`
- `cfg-if@1.0.5`
- `cfg_aliases@0.2.2`
- `clap@4.6.10`
- `clap_builder@4.6.10`
- `clap_derive@4.6.9`
- `clap_lex@1.1.2`
- `cmake@0.1.58`
- `const-oid@0.10.3`
- `cookie@0.18.3`
- `cpufeatures@0.3.1`
- `crc32fast@1.5.6`
- `crossbeam-channel@0.5.17`
- `crossbeam-utils@0.8.23`
- `crypto-common@0.2.2`
- `ctor@1.0.14`
- `darling@0.24.1`
- `darling_core@0.24.1`
- `darling_macro@0.24.1`
- `der@0.8.3`
- `deranged@0.5.9`
- `derive_more@2.1.1`
- `derive_more-impl@2.1.1`
- `digest@0.11.3`
- `dirs@7.0.0`
- `dirs-sys@0.5.0`
- `displaydoc@0.2.7`
- `document-features@0.2.12`
- `dom_query@0.28.0`
- `dpi@0.1.2`
- `dtoa@1.0.11`
- `dyn-clone@1.0.20`
- `embed-resource@3.0.12`
- `equivalent@1.0.3`
- `erased-serde@0.4.11`
- `fastrand@2.5.0`
- `fdeflate@0.3.7`
- `find-msvc-tools@0.1.16`
- `flate2@1.1.11`
- `fnv@1.0.7`
- `form_urlencoded@1.2.3`
- `fs_extra@1.3.0`
- `getrandom@0.3.4`
- `getrandom@0.4.3`
- `glob@0.3.4`
- `gpu-allocator@0.28.0`
- `half@2.7.1`
- `hashbrown@0.12.3`
- `hashbrown@0.16.1`
- `hashbrown@0.17.2`
- `heck@0.5.0`
- `html5ever@0.39.0`
- `http@1.5.0`
- `httparse@1.10.1`
- `hybrid-array@0.4.15`
- `ico@0.6.0`
- `ident_case@1.0.1`
- `idna@1.1.0`
- `idna_adapter@1.2.2`
- `image@0.25.10`
- `image-webp@0.2.4`
- `indexmap@1.9.3`
- `indexmap@2.14.2`
- `infer@0.22.0`
- `itoa@1.0.19`
- `jobserver@0.1.35`
- `json-patch@4.2.0`
- `jsonptr@0.7.1`
- `keyboard-types@0.8.3`
- `lazy_static@1.5.1`
- `libc@0.2.191`
- `libm@0.2.16`
- `litrs@1.1.0`
- `lock_api@0.4.14`
- `log@0.4.35`
- `markup5ever@0.39.0`
- `matchers@0.2.0`
- `matrixmultiply@0.3.11`
- `memchr@2.8.3`
- `mime@0.3.18`
- `miniz_oxide@0.8.9`
- `miniz_oxide@0.9.1`
- `muda@0.20.0`
- `naga@30.0.2`
- `naga-types@30.0.2`
- `native-tls@0.2.18`
- `ndarray@0.17.2`
- `new_debug_unreachable@1.0.6`
- `nu-ansi-term@0.50.3`
- `num-complex@0.4.6`
- `num-conv@0.2.2`
- `num-integer@0.1.47`
- `num-traits@0.2.19`
- `once_cell@1.21.4`
- `ordered-float@5.5.1`
- `ort@2.0.0-rc.15`
- `ort-sys@2.0.0-rc.15`
- `parking_lot@0.12.5`
- `parking_lot_core@0.9.12`
- `pem-rfc7468@1.0.0`
- `percent-encoding@2.3.2`
- `phf@0.13.1`
- `phf_codegen@0.13.1`
- `phf_generator@0.13.1`
- `phf_macros@0.13.1`
- `phf_shared@0.13.1`
- `pin-project-lite@0.2.19`
- `plist@1.10.5`
- `png@0.18.1`
- `pollster@1.0.3`
- `powerfmt@0.2.1`
- `precomputed-hash@0.1.1`
- `presser@0.3.1`
- `proc-macro2@1.0.107`
- `profiling@1.0.18`
- `quick-error@2.0.1`
- `quick-xml@0.42.0`
- `quote@1.0.47`
- `range-alloc@0.1.5`
- `raw-window-handle@0.6.2`
- `rawpointer@0.2.1`
- `regex@1.13.2`
- `regex-automata@0.4.19`
- `regex-syntax@0.8.12`
- `renderdoc-sys@1.1.0`
- `rustc-hash@1.1.0`
- `rustc-hash@2.1.3`
- `rustc_version@0.4.1`
- `rustls@0.23.48`
- `rustls-pki-types@1.16.0`
- `same-file@1.0.6`
- `schannel@0.1.31`
- `schemars@0.8.22`
- `schemars_derive@0.8.22`
- `scopeguard@1.2.0`
- `semver@1.0.28`
- `serde@1.0.230`
- `serde-untagged@0.1.9`
- `serde_core@1.0.230`
- `serde_derive@1.0.230`
- `serde_derive_internals@0.29.1`
- `serde_json@1.0.157`
- `serde_repr@0.1.21`
- `serde_spanned@1.1.3`
- `serde_with@3.25.0`
- `serde_with_macros@3.25.0`
- `serialize-to-javascript@0.1.2`
- `serialize-to-javascript-impl@0.1.2`
- `servo_arc@0.4.3`
- `sha2@0.11.3`
- `sharded-slab@0.1.7`
- `shlex@2.0.1`
- `simd-adler32@0.3.10`
- `siphasher@1.0.4`
- `smallvec@1.16.6`
- `softbuffer@0.4.8`
- `stable_deref_trait@1.2.1`
- `static_assertions@1.1.0`
- `static_vcruntime@3.0.0`
- `string_cache@0.9.0`
- `string_cache_codegen@0.6.1`
- `strsim@0.11.1`
- `symlink@0.1.0`
- `syn@2.0.119`
- `syn@3.0.10`
- `synstructure@0.14.0`
- `tauri@2.12.7`
- `tauri-build@2.7.6`
- `tauri-codegen@2.7.6`
- `tauri-macros@2.7.6`
- `tauri-runtime@2.12.4`
- `tauri-runtime-wry@2.12.5`
- `tauri-utils@2.10.4`
- `tauri-winres@0.3.7`
- `tendril@0.5.1`
- `thiserror@2.0.21`
- `thiserror-impl@2.0.21`
- `thread_local@1.1.10`
- `time@0.3.55`
- `time-core@0.1.9`
- `time-macros@0.2.32`
- `tokio@1.54.1`
- `toml@1.2.3+spec-1.1.0`
- `toml_datetime@1.1.3+spec-1.1.0`
- `toml_parser@1.1.7+spec-1.1.0`
- `toml_writer@1.2.0+spec-1.1.0`
- `tracing@0.1.44`
- `tracing-appender@0.2.5`
- `tracing-core@0.1.36`
- `tracing-subscriber@0.3.23`
- `typeid@1.0.3`
- `typenum@1.20.1`
- `unicode-ident@1.0.27`
- `unicode-segmentation@1.13.3`
- `unicode-width@0.2.3`
- `ureq@3.6.0`
- `ureq-proto@0.7.2`
- `url@2.5.9`
- `urlpattern@0.6.0`
- `utf8-zero@0.8.1`
- `utf8_iter@1.1.0`
- `utf_types@1.0.0`
- `uuid@1.29.3`
- `version_check@0.9.5`
- `vswhom@0.1.0`
- `vswhom-sys@0.1.3`
- `walkdir@2.5.1`
- `web-time@1.1.0`
- `web_atoms@0.2.6`
- `webview2-com@0.39.1`
- `webview2-com-macros@0.8.1`
- `webview2-com-sys@0.39.1`
- `wgpu@30.0.2`
- `wgpu-core@30.0.2`
- `wgpu-core-deps-windows-linux-android@30.0.2`
- `wgpu-hal@30.0.2`
- `wgpu-naga-bridge@30.0.2`
- `wgpu-types@30.0.2`
- `winapi-util@0.1.11`
- `window-vibrancy@0.8.1`
- `windows@0.62.2`
- `windows-collections@0.3.2`
- `windows-core@0.62.2`
- `windows-future@0.3.2`
- `windows-implement@0.60.2`
- `windows-interface@0.59.3`
- `windows-link@0.2.1`
- `windows-numerics@0.3.1`
- `windows-result@0.4.1`
- `windows-strings@0.5.1`
- `windows-sys@0.61.2`
- `windows-threading@0.2.1`
- `windows-version@0.1.7`
- `winnow@1.0.5`
- `winreg@0.56.0`
- `wry@0.57.4`
- `zerocopy@0.8.66`
- `zerocopy-derive@0.8.66`
- `zeroize@1.9.2`
- `zmij@1.0.23`
- `zune-core@0.5.3`
- `zune-jpeg@0.5.15`

### MIT-0 (2)

- `aws-lc-sys@0.47.0`
- `dunce@1.0.5`

### MPL-2.0 (5)

- `cssparser@0.37.0`
- `cssparser-macros@0.7.1`
- `dtoa-short@0.3.5`
- `option-ext@0.2.0`
- `selectors@0.38.0`

### Unicode-3.0 (19)

- `icu_collections@2.4.0`
- `icu_locale_core@2.4.0`
- `icu_normalizer@2.4.0`
- `icu_normalizer_data@2.4.0`
- `icu_properties@2.4.0`
- `icu_properties_data@2.4.0`
- `icu_provider@2.4.0`
- `litemap@0.8.3`
- `potential_utf@0.1.6`
- `tinystr@0.8.5`
- `unicode-ident@1.0.27`
- `writeable@0.6.4`
- `yoke@0.8.4`
- `yoke-derive@0.8.4`
- `zerofrom@0.1.8`
- `zerofrom-derive@0.1.8`
- `zerotrie@0.2.5`
- `zerovec@0.11.9`
- `zerovec-derive@0.11.7`

### Unlicense (7)

- `aho-corasick@1.1.5`
- `byteorder@1.5.0`
- `byteorder-lite@0.1.0`
- `memchr@2.8.3`
- `same-file@1.0.6`
- `walkdir@2.5.1`
- `winapi-util@0.1.11`

### Zlib (9)

- `bytemuck@1.25.2`
- `bytemuck_derive@1.12.1`
- `foldhash@0.2.0`
- `miniz_oxide@0.8.9`
- `miniz_oxide@0.9.1`
- `raw-window-handle@0.6.2`
- `static_vcruntime@3.0.0`
- `zune-core@0.5.3`
- `zune-jpeg@0.5.15`

### Unlicensed (14)

- `dd-analysis@0.1.0`
- `dd-audio@0.1.0`
- `dd-core@0.1.0`
- `dd-diagnostics@0.1.0`
- `dd-dock@0.1.0`
- `dd-dsp@0.1.0`
- `dd-inference@0.1.0`
- `dd-ipc@0.1.0`
- `dd-models@0.1.0`
- `dd-platform@0.1.0`
- `dd-renderer@0.1.0`
- `discodesk-engine@0.1.0`
- `discodesk-studio@0.1.0`
- `discodesk-telemetry@0.1.0`

