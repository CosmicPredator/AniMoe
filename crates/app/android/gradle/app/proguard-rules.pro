# AniMoe keeps JNI entry points reachable through the manifest-declared
# activity and the Java helper classes in dev.gpui.mobile / dev.animoe.
-keep class dev.animoe.** { *; }
-keep class dev.gpui.mobile.** { *; }
-keep class org.rustls.platformverifier.** { *; }
