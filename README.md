# Otto Discord Channel Package

First-party Otto package that provides the Discord channel and notification provider.

## Capabilities

- `channel` provider, version 1
- `notification` provider, version 1
- Channel role: `role.default.channel.discord`
- Setup check: `setup.default.channel.discord.ready`
- Runtime command produced by build: `bin/otto-channel-discord`

## Prerequisites

- Rust 1.88 or newer
- `cargo`
- Discord bot/application credentials for live channel operation

## Install In Otto

Use the Packages screen and install by GitHub URL:

```text
https://github.com/jpiepkow/otto-package-discord
```

Otto runs the manifest build command during install:

```sh
cargo build --release && mkdir -p bin && cp target/release/otto-channel-discord bin/otto-channel-discord
```

## Local Development

This package pins `otto-extension-sdk` and `otto-provider-runtime` to the core repo tag `sdk-v0.1.0`.
For local development before pushing that tag, temporarily add this patch to the package `Cargo.toml`:

```toml
[patch."ssh://git@github.com/jpiepkow/otto.git"]
otto-extension-sdk = { path = "../../crates/otto-extension-sdk" }
otto-provider-runtime = { path = "../../crates/otto-provider-runtime" }
```

Remove the patch before pushing the package repo.
