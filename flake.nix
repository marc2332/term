{
  description = "marcterm desktop and Android development environments";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {nixpkgs, rust-overlay, ...}: let
    systems = ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
    forEachSystem = nixpkgs.lib.genAttrs systems;
    packagesFor = system:
      import nixpkgs {
        inherit system;
        overlays = [rust-overlay.overlays.default];
      };
  in {
    formatter = forEachSystem (system: (packagesFor system).alejandra);
    devShells = forEachSystem (system: let
      pkgs = packagesFor system;
      rust = pkgs.rust-bin.stable."1.95.0".default.override {
        extensions = ["rust-src" "rust-analyzer" "rustfmt" "clippy"];
      };
      nativeLibraries = with pkgs;
        [openssl fontconfig freetype]
        ++ lib.optionals stdenv.hostPlatform.isLinux [
          libGL
          libx11
          libxcursor
          libxi
          libxrandr
          libxkbcommon
          udev
          vulkan-loader
          wayland
        ];
      tools = with pkgs; [clang cmake curl git just pkg-config python3 taplo alejandra];
      desktopShell = pkgs.mkShell {
        packages = [rust] ++ tools ++ nativeLibraries;
        LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
        shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
          export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath nativeLibraries}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
        '';
      };
    in {
      default = desktopShell;
      desktop = desktopShell;
      server = pkgs.mkShell {
        packages = [rust pkgs.just pkgs.pkg-config pkgs.openssl];
      };
    } // pkgs.lib.optionalAttrs (system == "x86_64-linux") (let
      androidPkgs = import nixpkgs {
        inherit system;
        config = {
          allowUnfree = true;
          android_sdk.accept_license = true;
        };
      };
      androidSdk = (androidPkgs.androidenv.composeAndroidPackages {
        platformVersions = ["36" "36.1"];
        buildToolsVersions = ["36.0.0"];
        includeNDK = true;
        ndkVersions = ["28.2.13676358"];
        includeCmake = false;
      }).androidsdk;
      sdkPath = "${androidSdk}/libexec/android-sdk";
      ndkPath = "${sdkPath}/ndk/28.2.13676358";
      androidRust = rust.override {
        targets = ["aarch64-linux-android" "x86_64-linux-android"];
      };
    in {
      android = pkgs.mkShell {
        packages = [androidRust androidSdk pkgs.cargo-ndk pkgs.jdk21] ++ tools;
        ANDROID_HOME = sdkPath;
        ANDROID_SDK_ROOT = sdkPath;
        ANDROID_NDK_HOME = ndkPath;
        ANDROID_NDK = ndkPath;
        ANDROID_JAR = "${sdkPath}/platforms/android-36/android.jar";
        CC_aarch64_linux_android = "${ndkPath}/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android31-clang";
        CXX_aarch64_linux_android = "${ndkPath}/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android31-clang++";
        AR_aarch64_linux_android = "${ndkPath}/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar";
        CC_x86_64_linux_android = "${ndkPath}/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android31-clang";
        CXX_x86_64_linux_android = "${ndkPath}/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android31-clang++";
        AR_x86_64_linux_android = "${ndkPath}/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar";
        JAVA_HOME = "${pkgs.jdk21}";
        LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
        GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdkPath}/build-tools/36.0.0/aapt2";
      };
    }));
  };
}
