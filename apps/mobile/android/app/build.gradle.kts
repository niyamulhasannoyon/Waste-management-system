import java.io.FileInputStream
import java.util.Properties

plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
    id("com.google.gms.google-services")
}

val keystoreProperties = Properties()
val keystorePropertiesFile = rootProject.file("key.properties").let {
    if (it.exists()) it else project.file("key.properties")
}
if (keystorePropertiesFile.exists()) {
    keystoreProperties.load(FileInputStream(keystorePropertiesFile))
}

android {
    namespace = "bd.gov.savar.clean_savar_mobile"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        // TODO: Specify your own unique Application ID (https://developer.android.com/studio/build/application-id.html).
        applicationId = "bd.gov.savar.clean_savar_mobile"
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName

        // Restrict bundled locale resources to English and Bengali to strip unused Google Play Services/Firebase translations
        resourceConfigurations += listOf("en", "bn")
    }


    signingConfigs {
        create("release") {
            keyAlias = keystoreProperties.getProperty("keyAlias")
                ?: System.getenv("KEY_ALIAS")
            keyPassword = keystoreProperties.getProperty("keyPassword")
                ?: System.getenv("KEY_PASSWORD")
            storePassword = keystoreProperties.getProperty("storePassword")
                ?: System.getenv("STORE_PASSWORD")
            enableV1Signing = true
            enableV2Signing = true
            val storePath = keystoreProperties.getProperty("storeFile")
                ?: System.getenv("STORE_FILE")
            if (!storePath.isNullOrBlank()) {
                storeFile = file(storePath).let { appFile ->
                    if (appFile.exists()) appFile else rootProject.file(storePath)
                }
            }
        }
    }

    buildTypes {
        release {
            val releaseSigning = signingConfigs.getByName("release")
            val releaseStoreFile = releaseSigning.storeFile
            val hasValidReleaseKeystore = !releaseSigning.keyAlias.isNullOrBlank() &&
                !releaseSigning.keyPassword.isNullOrBlank() &&
                !releaseSigning.storePassword.isNullOrBlank() &&
                releaseStoreFile != null &&
                releaseStoreFile.exists()
            val allowUnsigned = System.getenv("ALLOW_UNSIGNED_RELEASE")
                ?.equals("true", ignoreCase = true) == true

            signingConfig = when {
                hasValidReleaseKeystore -> releaseSigning
                allowUnsigned -> null
                else -> {
                    val requestedTasks = gradle.startParameter.taskNames
                    val isReleaseTask = requestedTasks.any {
                        it.contains("release", ignoreCase = true)
                    }
                    if (isReleaseTask) {
                        throw GradleException(
                            "Release signing credentials missing: provide android/key.properties or STORE_FILE, STORE_PASSWORD, KEY_ALIAS, and KEY_PASSWORD (or set ALLOW_UNSIGNED_RELEASE=true for unsigned CI verification). Debug signing fallback is disabled.",
                        )
                    }
                    null
                }
            }
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    packaging {
        resources {
            excludes += listOf(
                "META-INF/LICENSE*",
                "META-INF/NOTICE*",
                "META-INF/DEPENDENCIES",
                "META-INF/androidx/**/LICENSE.txt",
            )
        }
        jniLibs {
            useLegacyPackaging = true
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
