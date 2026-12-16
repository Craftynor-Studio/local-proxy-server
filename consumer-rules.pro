-keepclasseswithmembernames,includedescriptorclasses class io.github.craftynor.loopbackproxy.LoopbackProxy {
    native <methods>;
}
-keep interface io.github.craftynor.loopbackproxy.CookieProvider { *; }
-keepclassmembers class * implements io.github.craftynor.loopbackproxy.CookieProvider {
    java.lang.String cookies(java.lang.String, java.lang.String, java.lang.String, java.lang.String);
}
-keepclassmembers class io.github.craftynor.loopbackproxy.LoopbackProxy$Configuration {
    public java.lang.String getRequestHeaders();
}
