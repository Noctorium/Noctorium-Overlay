# Noctorium Overlay

Now playing, the controls, the queue, search, lyrics and the library over a borderless or windowed game, for [Noctorium](https://github.com/Noctorium/Noctorium-Installer). Rust and egui.

It is not installed on its own. Noctorium downloads it from **Settings › Overlay**, opens it with the address of the wire it serves on this computer only, and keeps it up to date.

## Building

```bash
cargo test
cargo build --release
NOCTORIUM_ADDRESS="http://127.0.0.1:7320/?key=…" cargo run   # against a running Noctorium
```

The wire's types and the connection are `noctorium-client`, from [noctorium-frontends](https://github.com/Noctorium/noctorium-frontends), pinned to a tag in `Cargo.toml`. To work on both at once, put this in `.cargo/config.toml`:

```toml
paths = ["../noctorium-frontends/client"]
```

## Releasing

Versions are this repository's own, not Noctorium's.

1. Raise `version` in `Cargo.toml` and write what changed in `NOTES.md`.
2. Push a tag `v<version>`. [build.yml](.github/workflows/build.yml) publishes the four zips, `SHA256SUMS.txt` and a file named `wire-<number>`.

`WIRE` holds the number of the wire it speaks, explained in Noctorium-Base's `web/WIRE.md`. Noctorium takes the newest release with its own number.

## License

GPL-3.0, as the rest of Noctorium.