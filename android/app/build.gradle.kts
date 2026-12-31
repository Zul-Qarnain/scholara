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
        versionCode = 1
        versionName = "0.1.0-alpha.7"

        // The Rust bridge is built for ARM64 only (cargo-ndk, see
        // .github/workflows/android.yml); there is no x86_64 build, so
        // this APK does not run in x86_64 emulators.
        ndk {
            abiFilters += listOf("arm64-v8a")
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
