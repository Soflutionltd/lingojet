// Lingojet for Android: the Kotlin bindings (UniFFI, written by
// bindings/android/build.sh) and the native library for each ABI, as an AAR.
plugins {
    id("com.android.library")
    `maven-publish`
}

android {
    namespace = "com.soflution.lingojet"
    compileSdk = 36
    ndkVersion = "30.0.16248370"
    defaultConfig {
        minSdk = 24
        consumerProguardFiles("consumer-rules.pro")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    publishing {
        singleVariant("release") {
            withSourcesJar()
        }
    }
    testOptions {
        unitTests.all {
            // The unit tests run the Kotlin bindings on this machine, against
            // the library built for it (bindings/android/build.sh --host).
            it.systemProperty("jna.library.path", rootProject.file("../../target/release").absolutePath)
            it.environment("LINGOJET_MODELS", rootProject.file("../../models").absolutePath)
            // JNA loads the library: allowed, without the warning newer JDKs give.
            it.jvmArgs("--enable-native-access=ALL-UNNAMED")
        }
    }
}

dependencies {
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("junit:junit:4.13.2")
}

publishing {
    publications {
        register<MavenPublication>("release") {
            groupId = "com.soflution"
            artifactId = "lingojet"
            version = "0.1.0"
            afterEvaluate { from(components["release"]) }
        }
    }
}
