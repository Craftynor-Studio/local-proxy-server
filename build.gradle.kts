import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library") version "8.11.2"
    id("org.jetbrains.kotlin.android") version "2.2.10"
    id("maven-publish")
}

group = "io.github.craftynor"
version = providers.gradleProperty("releaseVersion").getOrElse("0.1.1")

android {
    namespace = "io.github.craftynor.loopbackproxy"
    compileSdk = 36
    ndkVersion = "27.0.12077973"
    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets["main"].jniLibs.srcDir(layout.buildDirectory.dir("generated/proxyJni"))
    publishing { singleVariant("release") { withSourcesJar() } }
}
kotlin { compilerOptions { jvmTarget.set(JvmTarget.JVM_17) } }

val buildNativeProxy = tasks.register<Exec>("buildNativeProxy") {
    val sdkProperties = Properties().apply {
        sequenceOf(file("local.properties"), rootProject.file("local.properties"))
            .firstOrNull { it.isFile }?.inputStream()?.use { load(it) }
    }
    val sdk = sdkProperties.getProperty("sdk.dir") ?: System.getenv("ANDROID_HOME") ?: error("Set sdk.dir or ANDROID_HOME")
    val output = layout.buildDirectory.dir("generated/proxyJni").get().asFile
    val abis = providers.gradleProperty("proxyAbis")
        .getOrElse("armeabi-v7a,arm64-v8a,x86,x86_64").split(',')
    require(abis.all { it in setOf("armeabi-v7a", "arm64-v8a", "x86", "x86_64") }) { "Unsupported Android ABI" }
    val cargoHome = System.getenv("CARGO_HOME") ?: File(System.getProperty("user.home"), ".cargo").absolutePath
    val cargo = File(cargoHome, "bin/cargo${if (System.getProperty("os.name").startsWith("Windows")) ".exe" else ""}")
    workingDir("src/main/rust")
    environment("ANDROID_NDK_HOME", File(sdk, "ndk/${android.ndkVersion}").absolutePath)
    environment("CARGO_TARGET_DIR", layout.buildDirectory.dir("rust-target").get().asFile.absolutePath)
    environment("RUSTFLAGS", "-C link-arg=-Wl,-z,max-page-size=16384")
    inputs.files(fileTree("src/main/rust") { exclude("target/**") })
    inputs.property("abis", abis)
    outputs.dir(output)
    doFirst { delete(output) }
    commandLine(listOf(if (cargo.isFile) cargo.absolutePath else "cargo", "ndk") +
        abis.flatMap { listOf("-t", it) } + listOf("--platform", "26", "-o", output.absolutePath, "build", "--release", "--locked"))
}
tasks.named("preBuild") { dependsOn(buildNativeProxy) }

publishing {
    repositories { maven { name = "releaseBundle"; url = uri(layout.buildDirectory.dir("maven")) } }
    publications {
        register<MavenPublication>("release") {
            artifactId = "local-proxy-server"
            afterEvaluate { from(components["release"]) }
            pom {
                name = "Local Proxy Server"
                description = "Token-authenticated loopback HTTP forwarding for Android."
                url = "https://github.com/Craftynor-Studio/local-proxy-server"
                licenses {
                    license { name = "MIT License"; url = "https://opensource.org/license/mit" }
                }
            }
        }
    }
}
