plugins {
    id("com.android.application")
}

android {
    namespace = "org.scholara.android"
    compileSdk = 35

    defaultConfig {
        applicationId = "org.scholara.android"
        minSdk = 26
        targetSdk = 35
        versionCode = 2
        versionName = "0.1.0-alpha.8"

        // arm64-v8a is the phone build; x86_64 is for the CI emulator
        // screenshot job. Both need a matching cargo-ndk target in
        // .github/workflows/android.yml (`cargo ndk -t arm64-v8a
        // -t x86_64 …`) — an ABI listed here without its
        // libscholara_android.so installs but cannot load the core.
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    sourceSets {
        getByName("main") {
            // Both are generated in CI (cargo-ndk output, seed_db example
            // output) and gitignored; a local build needs the same steps.
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }

    buildTypes {
        release {
            // Debug-signed on purpose: there is no maintainer keystore in
            // CI, and an unsigned APK cannot be installed. assembleDebug
            // is what the release workflow ships; see README.
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
