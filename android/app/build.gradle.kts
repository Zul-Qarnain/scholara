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
        versionCode = 4
        versionName = "0.1.0-alpha.10"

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
            // Generated in CI (cargo-ndk output) and gitignored; a local
            // build needs the same step. No seed library is bundled:
            // mobile v3 starts with an empty library.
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

    // Theme.VERSION reads the APK version instead of duplicating it.
    buildFeatures {
        buildConfig = true
    }
}

dependencies {
    // JVM unit tests for the pure-Java mobile logic (theme JSON,
    // BibTeX/RIS import, backup container, contrast, identifiers).
    testImplementation("junit:junit:4.13.2")
}
