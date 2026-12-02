# JNA and the UniFFI bindings are reached by reflection: keep them whole.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.soflution.lingojet.** { *; }
