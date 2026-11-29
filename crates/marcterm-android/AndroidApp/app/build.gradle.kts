import java.io.File
import java.security.MessageDigest
import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
}

val workspaceManifest = rootProject.file("../../../Cargo.toml")
val workspaceVersion = Regex("""(?m)^version = "([^"]+)"$""")
    .find(workspaceManifest.readText())?.groupValues?.get(1)
    ?: throw GradleException("Missing workspace package version in $workspaceManifest")

android {
    namespace = "io.marc.term"
    compileSdk {
        version = release(36) {
            minorApiLevel = 1
        }
    }

    defaultConfig {
        applicationId = "io.marc.term"
        minSdk = 31
        targetSdk = 36
        versionCode = 1
        versionName = workspaceVersion
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            if (providers.gradleProperty("localRelease").orNull == "true") {
                signingConfig = signingConfigs.getByName("debug")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(project(":freya-android"))
}

val buildRustLibrary by tasks.registering(Exec::class) {
    var hostToolchainDirectory: File? = null
    workingDir(rootProject.projectDir.parentFile)
    val androidHome = providers.environmentVariable("ANDROID_HOME")
        .orElse(providers.environmentVariable("ANDROID_SDK_ROOT"))
    doFirst {
        val sdkDirectory = androidHome.orNull
            ?: throw GradleException("Set ANDROID_HOME or enter nix develop .#android")
        environment("ANDROID_HOME", sdkDirectory)
        environment("ANDROID_JAR", "$sdkDirectory/platforms/android-36/android.jar")
        val ndkDirectory = providers.environmentVariable("ANDROID_NDK_HOME")
            .orElse(providers.environmentVariable("ANDROID_NDK")).orNull
            ?: "$sdkDirectory/ndk/28.2.13676358"
        val ndkProperties = Properties().apply {
            file("$ndkDirectory/source.properties").inputStream().use { load(it) }
        }
        val ndkMajorVersion = ndkProperties.getProperty("Pkg.Revision")
            ?.substringBefore('.')?.toIntOrNull()
        if (ndkMajorVersion == null || ndkMajorVersion < 28) {
            throw GradleException("NDK r28 or newer is required for a 16 KB-aligned libc++_shared.so. Update ANDROID_NDK_HOME and ANDROID_NDK, or re-enter nix develop .#android")
        }
        val hostToolchain = file("$ndkDirectory/toolchains/llvm/prebuilt")
            .listFiles()?.singleOrNull { it.isDirectory }
            ?: throw GradleException("Cannot locate the NDK host toolchain in $ndkDirectory")
        hostToolchainDirectory = hostToolchain
        environment("ANDROID_NDK_HOME", ndkDirectory)
        environment("ANDROID_NDK", ndkDirectory)
        val windows = System.getProperty("os.name").startsWith("Windows")
        val cargoNdkName = if (windows) "cargo-ndk.exe" else "cargo-ndk"
        val cargoNdk = environment["PATH"].toString().split(File.pathSeparator)
            .map { File(it, cargoNdkName) }
            .firstOrNull { it.isFile && it.canExecute() }
            ?: throw GradleException("Cannot locate $cargoNdkName on PATH")
        val toolchainIdentity = "${cargoNdk.canonicalPath}\n${file(ndkDirectory).canonicalPath}"
        val cacheKey = MessageDigest.getInstance("SHA-256")
            .digest(toolchainIdentity.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }
        val cargoTargetDirectory = rootProject.file(".gradle/cargo/$cacheKey")
        environment("CARGO_TARGET_DIR", cargoTargetDirectory.absolutePath)
        args("--target-dir", cargoTargetDirectory.absolutePath)
        val suffix = if (windows) ".cmd" else ""
        listOf("aarch64", "x86_64").forEach { architecture ->
            environment("CC_${architecture}_linux_android", "${hostToolchain.absolutePath}/bin/$architecture-linux-android31-clang$suffix")
            environment("CXX_${architecture}_linux_android", "${hostToolchain.absolutePath}/bin/$architecture-linux-android31-clang++$suffix")
            environment("AR_${architecture}_linux_android", "${hostToolchain.absolutePath}/bin/llvm-ar${if (suffix.isEmpty()) "" else ".exe"}")
        }
    }
    doLast {
        val toolchain = hostToolchainDirectory ?: throw GradleException("NDK toolchain was not initialized")
        mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android").forEach { (abi, target) ->
            val runtime = file("${toolchain.absolutePath}/sysroot/usr/lib/$target/libc++_shared.so")
            if (!runtime.isFile) throw GradleException("Missing Android C++ runtime: $runtime")
            val destinationDirectory = layout.projectDirectory.dir("src/main/jniLibs/$abi")
            project.delete(destinationDirectory.file(runtime.name))
            project.copy {
                from(runtime)
                into(destinationDirectory)
                filePermissions {
                    unix("644")
                }
            }
        }
    }
    commandLine(
        "cargo", "ndk",
        "-o", layout.projectDirectory.dir("src/main/jniLibs").asFile.absolutePath,
        "-t", "arm64-v8a",
        "-t", "x86_64",
        "--platform", "31",
        "build", "--locked", "--package", "marcterm-android", "--lib", "--release"
    )
}

tasks.named("preBuild") {
    dependsOn(buildRustLibrary)
}
