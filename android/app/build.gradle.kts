plugins {
    alias(libs.plugins.android)
    alias(libs.plugins.compose)
    alias(libs.plugins.serialization)
}

// One version for everything in the repository: the one in Cargo.toml.
val version = Regex("""(?m)^version = "(\d+)\.(\d+)\.(\d+)"""")
    .find(providers.fileContents(layout.projectDirectory.file("../../Cargo.toml")).asText.get())!!.groupValues

android {
    namespace = "com.idazmahai.phone"
    compileSdk { version = release(37) { minorApiLevel = 2 } }

    defaultConfig {
        applicationId = "com.idazmahai.phone"
        minSdk = 28
        targetSdk = 36
        // A build can be installed over an older one if its number is higher; CI counts its runs.
        versionCode = providers.environmentVariable("VERSION_CODE").orNull?.toInt() ?: 1
        versionName = version.drop(1).joinToString(".")
    }

    // The key isn't in the repository. Without it the release is signed like a debug build, which
    // is enough to try it, but a build from another computer can't be installed over it.
    val keystore = providers.environmentVariable("ANDROID_KEYSTORE").orNull
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
        }
    }

    buildFeatures.compose = true
    testOptions.unitTests.isIncludeAndroidResources = true
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint.warningsAsErrors = true
    // New versions come out every week: that isn't an error in the app.
    lint.disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion", "OldTargetApi")
}

/** The flags of the desktop app, as `flags/` in the app's assets. */
abstract class Flags : DefaultTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val from: DirectoryProperty

    @get:OutputDirectory
    abstract val into: DirectoryProperty

    @TaskAction
    fun copy() {
        from.get().asFile.copyRecursively(into.get().dir("flags").asFile, overwrite = true)
    }
}

val flags = tasks.register<Flags>("flags") { from = layout.projectDirectory.dir("../../assets/flags") }
androidComponents.onVariants { it.sources.assets?.addGeneratedSourceDirectory(flags, Flags::into) }

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.activity.compose)
    implementation(libs.core)
    implementation(libs.lifecycle)
    implementation(libs.work)
    implementation(libs.glance)
    implementation(libs.coil.compose)
    implementation(libs.coil.okhttp)
    implementation(libs.coil.svg)
    implementation(libs.okhttp)
    implementation(libs.serialization)
    implementation(libs.firebase.messaging)
    testImplementation(libs.junit)
    testImplementation(libs.mockwebserver)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.test)
    testImplementation(libs.robolectric)
    debugImplementation(platform(libs.compose.bom))
    debugImplementation(libs.compose.test.manifest)
}
