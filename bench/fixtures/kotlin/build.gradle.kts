plugins {
    kotlin("jvm") version "2.1.10"
    application
}
repositories { mavenCentral() }
dependencies {
    implementation("com.fasterxml.jackson.module:jackson-module-kotlin:2.18.2")
    testImplementation(kotlin("test"))
    testImplementation("org.junit.jupiter:junit-jupiter:5.11.4")
}
kotlin { jvmToolchain(17) }
tasks.test { useJUnitPlatform() }
application { mainClass.set("example.orderdesk.MainKt") }
