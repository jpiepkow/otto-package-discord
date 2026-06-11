# Move With Discord Channel Package

Phase 59 keeps generic provider contract coverage on fixtures. The remaining Discord-specific references in core tests are package behavior and manifest-corpus checks that should move with this package when it leaves the workspace.

## Tests To Relocate

- `crates/otto-extension-runtime/tests/capability_versioning.rs`
  - Covers the first-party manifest corpus entry for `default-channel-discord`, including accepted `provides` metadata and package icon presence.
- `crates/otto-extension-runtime/tests/default_provider_packages_worker_channel.rs`
  - Covers Discord channel package scan acceptance, role kind, setup check, UI form, schema count, capability ID, runtime command `otto-channel-discord`, and source binary existence.
- `crates/otto-control-plane/tests/control_api.rs`
  - Covers daemon settings defaults that persist `com.otto.discord:role.default.channel.discord`.

## Core Replacement

Core package-neutral channel-provider coverage now lives in `fixture-omni`.
