f:
    taplo fmt
    cargo +nightly-2026-03-15 fmt --all -- --error-on-unformatted --unstable-features

# Build a native Debian package
deb:
    cargo deb --package marcterm-desktop

check:
    cargo check --locked --workspace

dev:
    nix develop

dev-android:
    nix develop .#android

desktop *arguments:
    cargo run --locked --package marcterm-desktop {{arguments}}

android-preview:
    cargo run --locked --package marcterm-desktop --features simulate-android

desktop-release *arguments:
    cargo run --locked --release --package marcterm-desktop {{arguments}}

stop-dev-server:
    @echo "Stopping debug local servers ends all their terminal sessions."
    @pkill -INT -f '/debug/marcterm --run-local-server$' || test "$?" -eq 1

stop-local-server:
    @echo "Stopping the local Marcterm server ends all its terminal sessions."
    @pkill -INT -u "$(id -u)" -f '^(/[^ ]*/)?marcterm --run-local-server$' || test "$?" -eq 1

server *arguments:
    cargo run --locked --package marcterm-server -- {{arguments}}

server-release *arguments:
    cargo run --locked --release --package marcterm-server -- {{arguments}}

stop-server:
    @echo "Stopping release servers ends all their terminal sessions."
    @pkill -INT -f '/release/(marcterm --run-local-server|marcterm-server( .*)?)$' || test "$?" -eq 1

android-check:
    cargo ndk -t arm64-v8a --platform 31 check --locked --package marcterm-android --lib

android:
    cd crates/marcterm-android/AndroidApp && ./gradlew assembleDebug

android-install:
    cd crates/marcterm-android/AndroidApp && ./gradlew installDebug

android-release:
    cd crates/marcterm-android/AndroidApp && ./gradlew assembleRelease -PlocalRelease=true

android-install-release:
    cd crates/marcterm-android/AndroidApp && ./gradlew installRelease -PlocalRelease=true
