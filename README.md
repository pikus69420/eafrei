# eafrei

Web server built in Rust with .htaccess support and SMTP server\
![Static Badge](https://img.shields.io/badge/current_version-1.0.4-blue) ![Static Badge](https://img.shields.io/badge/pure-Rust-orange?logo=rust)

## Compiling

Rust >= 1.88 is required.

With script (only Linux, able to compile Windows and Linux):

```bash
chmod +x build.sh
./build.sh
```

Manual compiling:

```bash
# prep work
cargo install cargo-generate-rpm # for RPM packages
cargo install cargo-deb # for DEB packages
rustup target add x86_64-pc-windows-gnu # for Windows

# compiling
cargo check
cargo test
cargo build --release
cargo generate-rpm # for RPM packages
cargo deb # for DEB packages
cargo build --release --target x86_64-pc-windows-gnu # for Windows
```

Then run:

```bash
./target/release/eafrei
cargo run --release ## if you want to use cargo instead
```
## Contributing

Everyone can contribute to eafrei. For details how to contribute, please see [contribution guide](CONTRIBUTING.md). 
